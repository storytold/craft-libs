//! Checking a whole archive before any of it is used.
//!
//! Reading an entry checks that entry. A caller that installs or replaces something from an archive
//! wants to know about the entries it would pass over too: one that is damaged says that the download
//! is, whatever the others look like. Nothing unpacked is kept, so memory use does not follow the
//! archive's size. A [`VerifySink`] gets the unpacked bytes in the same pass.

use std::io::{ErrorKind, Read, Seek};
use std::ops::ControlFlow;

use zip::CompressionMethod;
use zip::read::ZipFile;

use super::SeekableArchive;
use super::descriptor::Streamed;
use super::unpack::Unpacker;
use crate::entry::{has_traversal_component, has_traversal_component_bytes, zip_file_has_no_data, zip_file_is_dir};
use crate::{Budget, Error};

/// Bytes unpacked between two calls of the caller's `progress`, at most.
const CHUNK: usize = 64 * 1024;

/// An entry that [`SeekableArchive::verify_into`] offers to its [`VerifySink`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OfferedEntry<'a> {
    /// The entry's position in the archive, as [`SeekableArchive::entry_name`] counts.
    pub index: usize,
    /// The name, as [`SeekableArchive::entry_name`] returns it: bytes that are not UTF-8 are read as code
    /// page 437. It has no path-traversal component.
    pub name: &'a str,
    /// The unpacked length the entry declares. The sink gets at most this many bytes.
    pub size: u64,
    /// Whether the entry is a directory, by the rules of [`SeekableArchive::entry_is_dir`].
    pub is_dir: bool,
}

/// What takes the unpacked entries from [`SeekableArchive::verify_into`].
///
/// For each offered entry, [`Self::begin`] comes first. When it returns `true`, the entry's bytes follow
/// in calls of [`Self::block`], and [`Self::end`] comes once all of them have passed the check. Entries
/// come one after another, in the archive's order. An error from any method ends the pass, and no method
/// is called again.
pub trait VerifySink {
    /// The error of the pass: the sink's own, and the archive's through `From`.
    type Error: From<Error>;

    /// Gets the bytes unpacked so far and the total declared, before the first entry and at least every
    /// 64 KiB, for the entries that the sink does not want too. Does nothing unless implemented.
    fn progress(&mut self, done: u64, total: u64) -> Result<(), Self::Error> {
        let _ = (done, total);
        Ok(())
    }

    /// Whether the sink wants the bytes of `entry`. An entry that it does not want is checked all the same.
    fn begin(&mut self, entry: &OfferedEntry<'_>) -> Result<bool, Self::Error>;

    /// Gets the next bytes of the entry begun last: at least one and at most 64 KiB. Their checksum has not
    /// been compared yet. An empty entry has no blocks.
    fn block(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;

    /// The entry begun last is complete, and its length and checksum are right. A later entry can still
    /// refuse the archive.
    fn end(&mut self) -> Result<(), Self::Error>;
}

/// The sink of [`SeekableArchive::verify`]: it wants no entry and passes the progress on.
struct Watch<F>(F);

/// Why a pass with a [`Watch`] ended early.
enum Stopped {
    Refused(Error),
    ByCaller,
}

impl From<Error> for Stopped {
    fn from(error: Error) -> Self {
        Self::Refused(error)
    }
}

impl<F: FnMut(u64, u64) -> ControlFlow<()>> VerifySink for Watch<F> {
    type Error = Stopped;

    fn progress(&mut self, done: u64, total: u64) -> Result<(), Stopped> {
        if (self.0)(done, total).is_break() { Err(Stopped::ByCaller) } else { Ok(()) }
    }

    fn begin(&mut self, _: &OfferedEntry<'_>) -> Result<bool, Stopped> {
        Ok(false)
    }

    fn block(&mut self, _: &[u8]) -> Result<(), Stopped> {
        Ok(())
    }

    fn end(&mut self) -> Result<(), Stopped> {
        Ok(())
    }
}

/// Why checking one entry ended early.
enum Fault<E> {
    /// The entry is damaged or cannot be checked.
    Entry(String),
    /// The sink returned an error.
    Sink(E),
}

impl<E> From<String> for Fault<E> {
    fn from(msg: String) -> Self {
        Self::Entry(msg)
    }
}

/// Ask `sink` whether it wants the entry at `index`. An entry whose name is unsafe is not offered.
fn offer<R: Read, S: VerifySink + ?Sized>(sink: &mut S, index: usize, file: &ZipFile<'_, R>) -> Result<bool, Fault<S::Error>> {
    if has_traversal_component_bytes(file.name_raw()) {
        return Ok(false);
    }
    let name = file.name().map_err(|e| e.to_string())?;
    if has_traversal_component(&name) {
        return Ok(false);
    }
    sink.begin(&OfferedEntry { index, name: &name, size: file.size(), is_dir: zip_file_is_dir(file) }).map_err(Fault::Sink)
}

/// Unpack the next bytes of `entry` into `chunk`, and return how many there are: at most `left`, what the
/// entry declares beyond the bytes unpacked before. The call that returns 0 makes the checks at the end.
fn unpack<R: Read>(entry: &mut Unpacker<'_, R>, chunk: &mut [u8], left: u64) -> Result<usize, String> {
    loop {
        match entry.read(chunk) {
            Ok(0) => return entry.finish().map(|()| 0),
            Ok(n) if n as u64 > left => return Err(format!("entry exceeds declared size of {} bytes", entry.entry().size())),
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

impl<R: Read + Seek> SeekableArchive<R> {
    /// Check every entry, whatever its name or kind, and refuse the archive at the first fault:
    ///
    /// - the entries together declare more than `max_total_bytes` (checked before any is unpacked);
    /// - two entries share a name or overlap, a local header disagrees with the central directory, or
    ///   a local header is missing from the directory;
    /// - an entry does not unpack to exactly the length and the CRC-32 it declares;
    /// - the DEFLATE stream of an entry ends before or after the compressed size that the entry declares.
    ///   An empty entry marked as deflated can also have no data at all;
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
    ///
    /// [`Self::verify_into`] makes this check too and hands out the unpacked entries on the way, so that a
    /// caller that wants both unpacks the archive only once.
    pub fn verify(&mut self, max_total_bytes: u64, progress: impl FnMut(u64, u64) -> ControlFlow<()>) -> Result<ControlFlow<()>, Error> {
        let (total, starts) = self.verify_headers(max_total_bytes)?;
        match self.verify_entries(total, &starts, &mut Watch(progress)) {
            Ok(()) => Ok(ControlFlow::Continue(())),
            Err(Stopped::ByCaller) => Ok(ControlFlow::Break(())),
            Err(Stopped::Refused(error)) => Err(error),
        }
    }

    /// Check every entry as [`Self::verify`] does, and hand the entries that `sink` wants to it while they
    /// are unpacked for the check.
    ///
    /// Use nothing that the sink has taken before this method has returned `Ok`. Until then a later entry
    /// can still refuse the archive, so write to a staging folder, publish it after `Ok`, and delete it after
    /// an error.
    ///
    /// The limit, the headers, the names that two entries share and the overlaps are checked before the first
    /// call of the sink. Two entries whose stored names differ but decode to the same text, one from UTF-8 and
    /// one from code page 437, refuse the archive here, while [`Self::verify`] accepts them.
    ///
    /// An entry is offered once its data descriptor is checked and its first bytes are unpacked, so an
    /// encrypted entry or one with an unknown compression method refuses the archive without being offered.
    /// An entry whose name has a path-traversal component is checked but not offered, and the result does not
    /// tell. [`Self::has_traversal_component`] is for a caller that refuses such an archive.
    ///
    /// The sink gets at most `max_total_bytes` bytes in all. They are not charged to [`Self::budget`]. An
    /// error that the sink returns ends the pass and is returned: the archive is not verified.
    pub fn verify_into<S: VerifySink + ?Sized>(&mut self, max_total_bytes: u64, sink: &mut S) -> Result<(), S::Error> {
        let (total, starts) = self.verify_headers(max_total_bytes)?;
        self.verify_decoded_names()?;
        self.verify_entries(total, &starts, sink)
    }

    /// Refuse two entries whose stored names differ but decode to the same text. Code page 437 gives every
    /// byte its own character, so one of the two is UTF-8 and is found by the decoded name of the other.
    fn verify_decoded_names(&self) -> Result<(), Error> {
        for (index, raw) in self.zip.file_names_raw().enumerate() {
            if std::str::from_utf8(raw).is_ok() {
                continue;
            }
            let name = self.name_for_error(index);
            if self.zip.index_for_name_raw(name.as_bytes()).is_some() {
                return Err(Error::Entry { name, msg: "another entry has the same name in another encoding".into() });
            }
        }
        Ok(())
    }

    /// The part of the check that unpacks. `total` and `starts` are what [`Self::verify_headers`] returned.
    fn verify_entries<S: VerifySink + ?Sized>(&mut self, total: u64, starts: &[u64], sink: &mut S) -> Result<(), S::Error> {
        let mut done = 0;
        sink.progress(done, total)?;
        let mut chunk = vec![0; CHUNK];
        for index in 0..self.zip.len() {
            self.verify_descriptor(index, starts).map_err(|msg| self.entry_error(index, msg))?;
            match self.verify_entry(index, &mut chunk, sink, (done, total)) {
                Ok(read) => done += read,
                Err(Fault::Entry(msg)) => return Err(self.entry_error(index, msg).into()),
                Err(Fault::Sink(error)) => return Err(error),
            }
        }
        Ok(())
    }

    /// The part of the check that unpacks nothing. Returns the bytes that the entries declare together, and
    /// where each local header and the central directory start, in order.
    fn verify_headers(&mut self, max_total_bytes: u64) -> Result<(u64, Vec<u64>), Error> {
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
        Ok((declared.used(), starts))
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

    /// Unpack the entry at `index` into `chunk` over and over, and return its length. `sink` gets each
    /// filled `chunk` if it wants the entry. `done` and `total` are the bytes unpacked before this entry and
    /// the bytes that all entries declare.
    fn verify_entry<S: VerifySink + ?Sized>(
        &mut self,
        index: usize,
        chunk: &mut [u8],
        sink: &mut S,
        (done, total): (u64, u64),
    ) -> Result<u64, Fault<S::Error>> {
        let deflated = {
            // This refuses an entry that cannot be read without a password, which the raw data does not show.
            let file = self.zip.by_index(index).map_err(|e| e.to_string())?;
            if zip_file_has_no_data(&file) {
                if offer(sink, index, &file)? {
                    sink.end().map_err(Fault::Sink)?;
                }
                return Ok(0);
            }
            file.compression() == CompressionMethod::Deflated
        };
        let mut entry = if deflated {
            Unpacker::deflate(self.zip.by_index_raw(index).map_err(|e| e.to_string())?)
        } else {
            Unpacker::Zip(self.zip.by_index(index).map_err(|e| e.to_string())?)
        };
        let declared = entry.entry().size();
        // The decoder is made by the first read, so only that tells whether there is one for the method.
        let mut n = unpack(&mut entry, chunk, declared)?;
        let wanted = offer(sink, index, entry.entry())?;
        let mut read = 0u64;
        while n > 0 {
            read += n as u64;
            if wanted {
                sink.block(&chunk[..n]).map_err(Fault::Sink)?;
            }
            sink.progress(done + read, total).map_err(Fault::Sink)?;
            n = unpack(&mut entry, chunk, declared - read)?;
        }
        if read != declared {
            return Err(format!("entry ended after {read} bytes, declared {declared}").into());
        }
        if wanted {
            sink.end().map_err(Fault::Sink)?;
        }
        Ok(read)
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
