#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

//! Optical disc images: UDF 1.02 with an ISO 9660 bridge (the file system of DVD-Video discs and of
//! most DVD-ROMs), UDF 2.50 with a metadata partition (the file system of Blu-ray discs), written
//! from a tree of files and read back.
//!
//! Clean room, written from ECMA-167 3rd edition, OSTA UDF 1.02 and 2.50 and ECMA-119 4th edition;
//! no other implementation was consulted. Ported from DiscCraft. No dependencies beyond `std` and
//! `chrono` (the descriptors' timestamps), no `unsafe`.
//!
//! - [`write_bridge`] writes a UDF 1.02 + ISO 9660 image. A [`FirstDir`] puts one directory's files
//!   first on the disc, in the order given, with the sector gaps asked for: what DVD-Video needs for
//!   `VIDEO_TS` ([`dvd::video_ts`]). The rest of the tree follows.
//! - [`write_udf250`] writes a UDF 2.50 image: the descriptors and the metadata partition (with its
//!   mirror) first, the files' data after them.
//! - [`list_udf`] and [`list_iso9660`] list an image's files and directories and where their data
//!   lies. They read images from anywhere: every size, offset and count from the image is checked,
//!   and [`ReadLimits`] bounds what one listing reads.
//!
//! The writers stream: the image is written front to back into any [`Write`](std::io::Write), one
//! source file at a time, so an image larger than memory needs only a buffered file.

mod bridge;
mod content;
mod desc;
mod desc250;
pub mod dvd;
mod iso9660;
mod read;
mod sink;
#[cfg(test)]
mod tests;
mod time;
mod udf250;

pub use bridge::{FirstDir, FirstDirFile, write_bridge};
pub use read::{Data, Entry, Extent, ReadLimits, list_iso9660, list_iso9660_with, list_udf, list_udf_with};
pub use udf250::write_udf250;

use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The logical sector (and logical block) size of every image this crate writes and reads.
pub const SECTOR_SIZE: usize = 2048;

/// The implementation identifier [`WriteOptions::new`] records (UDF 2.1.5.2).
pub const DEFAULT_IMPLEMENTATION_ID: &str = "*craft-udf";

/// Where a file's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A file on disk, read when the image is written. Its size is taken before anything is
    /// written, and a file that changes size meanwhile stops the image with
    /// [`Error::SourceChanged`].
    Path(PathBuf),
    /// Bytes in memory.
    Bytes(Vec<u8>),
}

impl Source {
    /// The number of bytes the image will hold for this source.
    fn size(&self) -> Result<u64, Error> {
        match self {
            Source::Path(path) => std::fs::metadata(path).map(|meta| meta.len()).map_err(|error| Error::io(&path.display().to_string(), error)),
            Source::Bytes(bytes) => u64::try_from(bytes.len()).map_err(|_| Error::InvalidInput("a source is too large".into())),
        }
    }

    /// A name for error messages.
    fn describe(&self) -> String {
        match self {
            Source::Path(path) => path.display().to_string(),
            Source::Bytes(_) => "bytes in memory".into(),
        }
    }

    /// Opens the source for reading.
    fn open(&self) -> Result<Box<dyn Read + '_>, Error> {
        match self {
            Source::Path(path) => {
                let file = std::fs::File::open(path).map_err(|error| Error::io(&path.display().to_string(), error))?;
                Ok(Box::new(file))
            }
            Source::Bytes(bytes) => Ok(Box::new(bytes.as_slice())),
        }
    }
}

/// One file of an image: its path inside the image (names joined by `/`) and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageFile {
    /// Path inside the image, such as `BDMV/STREAM/00001.m2ts`. Directories are made from the paths.
    pub path: String,
    /// The file's bytes.
    pub source: Source,
}

impl ImageFile {
    /// A file at `path` inside the image, with the bytes of `source`.
    pub fn new(path: impl Into<String>, source: Source) -> Self {
        ImageFile { path: path.into(), source }
    }
}

/// What every writer records besides the files.
#[derive(Clone, Debug)]
pub struct WriteOptions {
    /// The volume's name. UDF keeps it as it is: up to 31 Latin-1 characters, or 15 others (the
    /// rest is dropped). ISO 9660 takes [`WriteOptions::iso_label`].
    pub label: String,
    /// The ISO 9660 volume identifier of a bridge image, in d-characters (`A`-`Z`, `0`-`9`, `_`), at
    /// most 32. `None` takes [`WriteOptions::label`] upper-cased, with every other character
    /// replaced by `_`.
    pub iso_label: Option<String>,
    /// The recording time, in seconds since 1970-01-01 UTC. Every timestamp of the image is this
    /// one, so the same files and options give the same bytes.
    pub unix_time: i64,
    /// The implementation identifier recorded in the UDF descriptors (UDF 2.1.5.2: it names the
    /// program that wrote the volume; a leading `*` marks a developer's own identifier). At most 23
    /// ASCII characters. The ISO 9660 application identifier is made from it.
    pub implementation_id: String,
    /// Set to `true` from another thread to stop the image: the writer returns
    /// [`Error::Cancelled`] at the next chunk it copies. What was written up to then is not an image.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl WriteOptions {
    /// Options for a volume named `label`, recorded at the start of 1970 by
    /// [`DEFAULT_IMPLEMENTATION_ID`], with the ISO 9660 name made from `label` and no cancel flag.
    pub fn new(label: impl Into<String>) -> Self {
        WriteOptions { label: label.into(), iso_label: None, unix_time: 0, implementation_id: DEFAULT_IMPLEMENTATION_ID.into(), cancel: None }
    }

    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|flag| flag.load(Ordering::Relaxed))
    }
}

/// What a writer wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// The image's length in sectors of [`SECTOR_SIZE`] bytes.
    pub sectors: u32,
    /// The sector where the files' data starts: in a bridge image, the first file of the
    /// [`FirstDir`] (or where it would be); in a UDF 2.50 image, the first file in tree order, or 0
    /// when no file has data.
    pub first_file_sector: u32,
}

/// Errors from the writers and the readers.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Reading a source or the image, or writing the image, failed.
    Io {
        /// The file involved, or `image`.
        path: String,
        /// The error.
        error: std::io::Error,
    },
    /// The tree cannot be written: a name the file systems cannot hold, the same path twice, a
    /// directory and a file of one path, a file too large for the file system, or an image larger
    /// than 2^32 sectors.
    InvalidInput(String),
    /// A source file's size changed between the layout and the copy.
    SourceChanged(String),
    /// [`WriteOptions::cancel`] was set.
    Cancelled,
    /// The image is not one the reader can read: no volume structure, a damaged descriptor, or a
    /// reference outside the image.
    Invalid(String),
    /// The image uses something the reader does not read (see the README).
    Unsupported(String),
    /// The image asks for more than a [`ReadLimits`] value allows.
    LimitExceeded(String),
}

impl Error {
    pub(crate) fn io(path: &str, error: std::io::Error) -> Self {
        Error::Io { path: path.to_string(), error }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, error } => write!(f, "I/O error on {path}: {error}"),
            Error::InvalidInput(message) => write!(f, "cannot write the image: {message}"),
            Error::SourceChanged(message) => write!(f, "a source file changed while the image was written: {message}"),
            Error::Cancelled => f.write_str("the image was stopped"),
            Error::Invalid(message) => write!(f, "invalid image: {message}"),
            Error::Unsupported(message) => write!(f, "unsupported image: {message}"),
            Error::LimitExceeded(message) => write!(f, "image limit exceeded: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// `Error::InvalidInput` with `message`.
pub(crate) fn invalid_input(message: impl Into<String>) -> Error {
    Error::InvalidInput(message.into())
}

/// Checked `a + b` for layout arithmetic: an overflow means the image would be too large.
pub(crate) fn add_u32(a: u32, b: u32) -> Result<u32, Error> {
    a.checked_add(b).ok_or_else(|| invalid_input("the image would be larger than 2^32 sectors"))
}

/// The number of whole sectors `bytes` takes.
pub(crate) fn sectors_for(bytes: u64) -> Result<u32, Error> {
    u32::try_from(bytes.div_ceil(SECTOR_SIZE as u64)).map_err(|_| invalid_input("the image would be larger than 2^32 sectors"))
}
