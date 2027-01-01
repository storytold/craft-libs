//! Checking a whole archive before any of it is used.
//!
//! Reading an entry checks that entry. A caller that installs or replaces something from an archive
//! wants to know about the entries it would pass over too: one that is damaged says that the download
//! is, whatever the others look like. Nothing unpacked is kept, so memory use does not follow the
//! archive's size.

use std::io::{ErrorKind, Read, Seek};
use std::ops::ControlFlow;

use zip::CompressionMethod;

use super::SeekableArchive;
use super::descriptor::Streamed;
use crate::{Budget, Error};

/// Bytes unpacked between two calls of the caller's `progress`, at most.
const CHUNK: usize = 64 * 1024;

impl<R: Read + Seek> SeekableArchive<R> {
    /// Check every entry, whatever its name or kind, and refuse the archive at the first fault:
    ///
    /// - the entries together declare more than `max_total_bytes` (checked before any is unpacked);
    /// - two entries share a name or overlap, a local header disagrees with the central directory, or
    ///   a local header is missing from the directory;
    /// - an entry does not unpack to exactly the length and the CRC-32 it declares;
    /// - the data descriptor of a streamed entry is missing, or its checksum or lengths disagree with the
    ///   central directory. Every form is known: with or without the signature, with lengths of four or
    ///   eight bytes;
    /// - an entry cannot be checked, because it is encrypted or uses a compression method this crate
    ///   does not decode.
    ///
    /// A descriptor whose end is not certain is refused, so some archives that other readers open do not
    /// pass. This concerns a streamed entry that unpacks to nothing and has no ZIP64 field in its local
    /// header. Its descriptor with lengths of four bytes is also the start of the one with eight, so it
    /// must have four, and the next header must follow at once. Padding, a signature block or lengths of
    /// eight bytes there refuse the archive, whatever the bytes are.
    ///
    /// `progress` gets the bytes unpacked so far and the total declared, before the first entry and at
    /// least every 64 KiB. [`ControlFlow::Break`] from it stops the check, which then returns
    /// `Ok(ControlFlow::Break(()))`: the archive is not verified.
    ///
    /// Before the first `progress` call, the check reads each local header and searches every byte that
    /// belongs to no entry for local headers the directory does not list. That work follows the length
    /// of the file and not `max_total_bytes`, and it cannot be stopped: for a file from outside, limit
    /// its length before opening it.
    ///
    /// The limit is the check's own. Nothing is charged to [`Self::budget`], because nothing is kept.
    pub fn verify(&mut self, max_total_bytes: u64, mut progress: impl FnMut(u64, u64) -> ControlFlow<()>) -> Result<ControlFlow<()>, Error> {
        let mut declared = Budget::new("archive", max_total_bytes);
        for index in 0..self.zip.len() {
            let size = self.zip.by_index_raw(index).map(|raw| raw.size()).map_err(|e| self.entry_error(index, e.to_string()))?;
            if declared.charge(size).is_err() {
                return Err(Error::BudgetSpent { name: self.name_for_error(index), limit: max_total_bytes });
            }
        }
        self.zip.validate_header_consistency().map_err(|e| Error::NotZip(e.to_string()))?;

        // `zip` found no overlap, so an entry's data ends at or before the next of these.
        let mut starts = vec![self.zip.central_directory_start()];
        for index in 0..self.zip.len() {
            starts.push(self.zip.by_index_data(index).map_err(|e| self.entry_error(index, e.to_string()))?.header_start());
        }
        starts.sort_unstable();

        let (total, mut done) = (declared.used(), 0);
        if progress(done, total).is_break() {
            return Ok(ControlFlow::Break(()));
        }
        let mut chunk = vec![0; CHUNK];
        for index in 0..self.zip.len() {
            self.verify_descriptor(index, &starts).map_err(|msg| self.entry_error(index, msg))?;
            match self.verify_entry(index, &mut chunk, &mut |read| progress(done + read, total)) {
                Ok(ControlFlow::Continue(read)) => done += read,
                Ok(ControlFlow::Break(())) => return Ok(ControlFlow::Break(())),
                Err(msg) => return Err(self.entry_error(index, msg)),
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Compare what follows a streamed entry's data with the central directory. `starts` is where each
    /// local header and the central directory start, in order.
    fn verify_descriptor(&mut self, index: usize, starts: &[u64]) -> Result<(), String> {
        let raw = self.zip.by_index_raw(index).map_err(|e| e.to_string())?;
        if !raw.flags().is_using_data_descriptor() {
            return Ok(());
        }
        let header_start = raw.header_start();
        let entry = Streamed {
            crc32: raw.crc32(),
            compressed: raw.compressed_size(),
            uncompressed: raw.size(),
            header_start,
            data_start: raw.data_start().ok_or("the entry's data was not found")?,
            next_start: starts.get(starts.partition_point(|&start| start <= header_start)).copied().ok_or("nothing follows the entry")?,
        };
        drop(raw);
        entry.check_descriptor(&self.reader)
    }

    /// Unpack the entry at `index` into `chunk` over and over, and return its length. `progress` gets
    /// the bytes of this entry unpacked so far.
    fn verify_entry(
        &mut self,
        index: usize,
        chunk: &mut [u8],
        progress: &mut dyn FnMut(u64) -> ControlFlow<()>,
    ) -> Result<ControlFlow<(), u64>, String> {
        {
            // Some writers mark an empty file or folder as deflated and store nothing for it, not even
            // the two bytes of an empty DEFLATE stream. There is nothing to unpack. An empty entry that
            // is encrypted or uses another method goes on, so that opening it refuses it.
            let raw = self.zip.by_index_raw(index).map_err(|e| e.to_string())?;
            let readable = !raw.encrypted() && matches!(raw.compression(), CompressionMethod::Stored | CompressionMethod::Deflated);
            if readable && raw.size() == 0 && raw.compressed_size() == 0 && raw.crc32() == 0 {
                return Ok(ControlFlow::Continue(0));
            }
        }
        let mut entry = self.zip.by_index(index).map_err(|e| e.to_string())?;
        let declared = entry.size();
        let mut read = 0u64;
        loop {
            // The read that finds the end is the one that compares the checksum.
            let n = match entry.read(chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            };
            read += n as u64;
            if read > declared {
                return Err(format!("entry exceeds declared size of {declared} bytes"));
            }
            if progress(read).is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        if read != declared {
            return Err(format!("entry ended after {read} bytes, declared {declared}"));
        }
        Ok(ControlFlow::Continue(read))
    }

    fn entry_error(&self, index: usize, msg: String) -> Error {
        Error::Entry { name: self.name_for_error(index), msg }
    }

    /// The name of the entry at `index` for a message, also when it is not a safe path.
    fn name_for_error(&self, index: usize) -> String {
        match self.zip.name_for_index(index) {
            Some(Ok(name)) => name.into_owned(),
            _ => format!("entry {index}"),
        }
    }
}
