//! One reader for the `zip` index and for this crate's own reads of the raw bytes.
//!
//! `zip::ZipArchive` lends out its reader only by giving up the index, and what follows an entry's
//! data is not part of any entry it opens. The archive and [`super::SeekableArchive`] therefore hold a
//! handle each on the same reader. They share its position too: `zip` seeks before each entry it
//! opens, so a raw read is safe whenever no entry is open, which `&mut SeekableArchive` ensures.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A handle on a reader. A mutex and not a `RefCell`, so that an archive stays `Send`.
pub(super) struct SharedReader<R>(Arc<Mutex<R>>);

impl<R> SharedReader<R> {
    pub(super) fn new(reader: R) -> Self {
        Self(Arc::new(Mutex::new(reader)))
    }

    /// The reader. A panic in an earlier read leaves nothing half done here, so it does not matter.
    fn lock(&self) -> MutexGuard<'_, R> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<R> Clone for SharedReader<R> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<R: Read + Seek> SharedReader<R> {
    /// Fill `bytes` from the offset `at`.
    pub(super) fn read_exact_at(&self, at: u64, bytes: &mut [u8]) -> io::Result<()> {
        let mut reader = self.lock();
        reader.seek(SeekFrom::Start(at))?;
        reader.read_exact(bytes)
    }
}

impl<R: Read> Read for SharedReader<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.lock().read(bytes)
    }
}

impl<R: Seek> Seek for SharedReader<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.lock().seek(from)
    }
}
