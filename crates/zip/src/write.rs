//! A ZIP archive being written.

use std::io::{self, Cursor, Seek, SeekFrom, Write};

use crate::Error;

/// How an entry is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    /// Uncompressed: a `mimetype` entry that must be readable in place, or data that is
    /// compressed already.
    Stored,
    /// Deflate at level 6.
    Deflated,
    /// Deflate at the given level (0 to 9; higher is clamped).
    Level(u8),
}

/// The destination, which gets no more calls once one has failed: `zip::ZipWriter` finishes the archive when it is dropped,
/// after a failed write too.
struct Latch<W> {
    output: W,
    failed: bool,
}

impl<W> Latch<W> {
    fn check(&self) -> io::Result<()> {
        if self.failed { Err(io::Error::other("an earlier write to the destination failed")) } else { Ok(()) }
    }
}

impl<W: Write> Write for Latch<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check()?;
        // An interrupted write is made again here, as `write_all` does: the deflater's finish would report it as a failure.
        let written = loop {
            match self.output.write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => break result,
            }
        };
        // A destination that takes no bytes is full, which `write_all` reports as an error.
        self.failed = !matches!(written, Ok(count) if count > 0 || bytes.is_empty());
        written
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.check()?;
        self.output.write_all(bytes).inspect_err(|_| self.failed = true)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.check()?;
        self.output.flush().inspect_err(|_| self.failed = true)
    }
}

impl<W: Seek> Seek for Latch<W> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.check()?;
        self.output.seek(to).inspect_err(|_| self.failed = true)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        self.check()?;
        self.output.stream_position().inspect_err(|_| self.failed = true)
    }
}

/// A ZIP archive being written. The output is deterministic: the same (1980)
/// timestamp on every entry. Entries are written in the order they are added.
///
/// A destination that fails gets no more calls: every later entry and the finish return an error.
pub struct Writer<W: Write + Seek = Cursor<Vec<u8>>> {
    zip: zip::ZipWriter<Latch<W>>,
    legacy_utf8: bool,
    rollback_failed: bool,
}

impl Default for Writer<Cursor<Vec<u8>>> {
    fn default() -> Writer<Cursor<Vec<u8>>> {
        Writer::to_writer(Cursor::new(Vec::new()))
    }
}

impl Writer<Cursor<Vec<u8>>> {
    pub fn new() -> Writer<Cursor<Vec<u8>>> {
        Writer::default()
    }

    /// Writes the UTF-8 flag and version fields used by the previous dotLottie writer.
    ///
    /// This keeps stored archives byte-for-byte stable for existing users while still using the
    /// shared writer for entry encoding and validation.
    pub fn legacy_utf8() -> Writer<Cursor<Vec<u8>>> {
        Writer { legacy_utf8: true, ..Writer::default() }
    }

    /// The finished archive.
    pub fn finish(self) -> Result<Vec<u8>, Error> {
        self.check_rollback()?;
        let mut bytes = self.zip.finish().map(|latch| latch.output.into_inner()).map_err(|e| Error::Write(e.to_string()))?;
        if self.legacy_utf8 {
            patch_legacy_utf8_headers(&mut bytes)?;
        }
        Ok(bytes)
    }
}

impl<W: Write + Seek> Writer<W> {
    /// Starts writing an archive directly to a seekable destination without buffering the whole
    /// archive in memory.
    pub fn to_writer(destination: W) -> Self {
        Self { zip: zip::ZipWriter::new(Latch { output: destination, failed: false }), legacy_utf8: false, rollback_failed: false }
    }

    /// Adds a directory entry with the deterministic 1980 timestamp.
    pub fn add_directory(&mut self, name: &str) -> Result<(), Error> {
        self.check_rollback()?;
        if crate::entry::has_traversal_component(name) {
            return Err(Error::Write(format!("{name}: path traversal components are not permitted")));
        }
        let options = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
        self.zip.add_directory(name, options).map_err(|e| Error::Write(format!("{name}: {e}")))
    }

    /// Adds an entry from a byte slice. A name the archive already has is an error.
    pub fn add(&mut self, name: &str, data: &[u8], compression: Compression) -> Result<(), Error> {
        self.add_entry(name, data, compression, 1, data.len() as u64 >= u64::from(u32::MAX) / 2)
    }

    /// Adds a stored entry whose payload starts on an `alignment`-byte boundary.
    ///
    /// Entries use ordinary ZIP headers, matching the USDZ writer this replaces;
    /// oversized entries fail rather than opting into ZIP64 headers.
    /// USDZ uses 64. Only powers of two from 1 through 4096 are accepted, bounding
    /// per-entry padding. This does not impose a total archive-size budget; callers
    /// retain their format-specific size and name policies. Discard the writer after
    /// a write error, just as for [`Self::add`]. Invalid alignment is rejected before
    /// starting an entry.
    pub fn add_stored_aligned(&mut self, name: &str, data: &[u8], alignment: u16) -> Result<(), Error> {
        if !alignment.is_power_of_two() || alignment > 4096 {
            return Err(Error::Write("alignment must be a power of two between 1 and 4096".into()));
        }
        self.add_entry(name, data, Compression::Stored, alignment, false)
    }

    fn add_entry(&mut self, name: &str, data: &[u8], compression: Compression, alignment: u16, large_file: bool) -> Result<(), Error> {
        self.check_rollback()?;
        if crate::entry::has_traversal_component(name) {
            return Err(Error::Write(format!("{name}: path traversal components are not permitted")));
        }
        let (method, level) = match compression {
            Compression::Stored => (zip::CompressionMethod::Stored, None),
            Compression::Deflated => (zip::CompressionMethod::Deflated, Some(6)),
            Compression::Level(l) => (zip::CompressionMethod::Deflated, Some(i64::from(l.min(9)))),
        };
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(level)
            .last_modified_time(zip::DateTime::default())
            .large_file(large_file)
            .with_alignment(alignment);
        let fail = |e: &dyn std::fmt::Display| Error::Write(format!("{name}: {e}"));
        self.zip.start_file(name, options).map_err(|e| fail(&e))?;
        self.zip.write_all(data).map_err(|e| fail(&e))
    }

    /// Adds an entry by streaming it into the compressor, so large generated entries need not
    /// first be buffered in memory. A name the archive already has is an error. An entry whose
    /// `write` returns an error of its own is rolled back and can be added again; after a write
    /// the destination refused, discard the writer.
    pub fn add_with(&mut self, name: &str, compression: Compression, write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>) -> Result<(), Error> {
        self.check_rollback()?;
        if crate::entry::has_traversal_component(name) {
            return Err(Error::Write(format!("{name}: path traversal components are not permitted")));
        }
        let (method, level) = match compression {
            Compression::Stored => (zip::CompressionMethod::Stored, None),
            Compression::Deflated => (zip::CompressionMethod::Deflated, Some(6)),
            Compression::Level(l) => (zip::CompressionMethod::Deflated, Some(i64::from(l.min(9)))),
        };
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(level)
            .last_modified_time(zip::DateTime::default())
            .large_file(true);
        let fail = |e: &dyn std::fmt::Display| Error::Write(format!("{name}: {e}"));
        self.zip.start_file(name, options).map_err(|e| fail(&e))?;
        if let Err(error) = write(&mut self.zip) {
            if let Err(rollback) = self.zip.abort_file() {
                self.rollback_failed = true;
                return Err(Error::Write(format!("{name}: {error} (rolling back the entry: {rollback})")));
            }
            return Err(fail(&error));
        }
        Ok(())
    }

    fn check_rollback(&self) -> Result<(), Error> {
        if self.rollback_failed {
            return Err(Error::Write("an earlier ZIP entry could not be rolled back".into()));
        }
        Ok(())
    }

    /// Finishes writing and returns the underlying destination.
    ///
    /// Legacy UTF-8 mode requires [`Writer::finish`] to apply its in-memory header patch.
    /// Calling this method in legacy mode consumes the writer and returns [`Error::Write`];
    /// use `finish` instead when constructing a writer with [`Writer::legacy_utf8`].
    pub fn finish_into(self) -> Result<W, Error> {
        self.check_rollback()?;
        // A generic destination need not support reads or header patching. Never silently
        // return an archive that omits the byte-compatibility contract of legacy mode.
        if self.legacy_utf8 {
            return Err(Error::Write("legacy UTF-8 output requires Writer::finish".into()));
        }
        self.zip.finish().map(|latch| latch.output).map_err(|e| Error::Write(e.to_string()))
    }
}

fn get_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn get_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) -> Result<(), Error> {
    let dst = bytes
        .get_mut(at..at.checked_add(4).ok_or_else(|| Error::Write("ZIP header offset overflow".into()))?)
        .ok_or_else(|| Error::Write("short ZIP header".into()))?;
    dst.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn put_u16(bytes: &mut [u8], at: usize, value: u16) -> Result<(), Error> {
    let dst = bytes
        .get_mut(at..at.checked_add(2).ok_or_else(|| Error::Write("ZIP header offset overflow".into()))?)
        .ok_or_else(|| Error::Write("short ZIP header".into()))?;
    dst.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

/// Patches the two header versions and UTF-8 bit to match the former dotLottie writer.
fn patch_legacy_utf8_headers(bytes: &mut [u8]) -> Result<(), Error> {
    const EOCD: u32 = 0x0605_4b50;
    const CENTRAL: u32 = 0x0201_4b50;
    const LOCAL: u32 = 0x0403_4b50;
    let eocd = bytes
        .windows(4)
        .rposition(|window| u32::from_le_bytes([window[0], window[1], window[2], window[3]]) == EOCD)
        .ok_or_else(|| Error::Write("missing ZIP end record".into()))?;
    let central_start = usize::try_from(get_u32(bytes, eocd + 16).ok_or_else(|| Error::Write("short ZIP end record".into()))?)
        .map_err(|_| Error::Write("ZIP central directory offset overflow".into()))?;
    let central_size = usize::try_from(get_u32(bytes, eocd + 12).ok_or_else(|| Error::Write("short ZIP end record".into()))?)
        .map_err(|_| Error::Write("ZIP central directory size overflow".into()))?;
    let central_end =
        central_start.checked_add(central_size).filter(|end| *end <= eocd).ok_or_else(|| Error::Write("invalid ZIP central directory".into()))?;
    let mut at = central_start;
    while at < central_end {
        if get_u32(bytes, at) != Some(CENTRAL) {
            return Err(Error::Write("invalid ZIP central directory entry".into()));
        }
        let name = usize::from(get_u16(bytes, at + 28).ok_or_else(|| Error::Write("short ZIP entry".into()))?);
        let extra = usize::from(get_u16(bytes, at + 30).ok_or_else(|| Error::Write("short ZIP entry".into()))?);
        let comment = usize::from(get_u16(bytes, at + 32).ok_or_else(|| Error::Write("short ZIP entry".into()))?);
        let length = 46usize
            .checked_add(name)
            .and_then(|n| n.checked_add(extra))
            .and_then(|n| n.checked_add(comment))
            .ok_or_else(|| Error::Write("ZIP entry size overflow".into()))?;
        let next = at.checked_add(length).filter(|next| *next <= central_end).ok_or_else(|| Error::Write("short ZIP entry".into()))?;
        let local = usize::try_from(get_u32(bytes, at + 42).ok_or_else(|| Error::Write("short ZIP entry".into()))?)
            .map_err(|_| Error::Write("ZIP local-header offset overflow".into()))?;
        if get_u32(bytes, local) != Some(LOCAL) {
            return Err(Error::Write("invalid ZIP local header".into()));
        }
        // Version 45 is required by ZIP64; retain it. Ordinary entries use 2.0 to match dotLottie.
        if get_u16(bytes, at + 6).is_some_and(|version| version < 45) {
            put_u16(bytes, at + 6, 20)?;
            put_u16(bytes, local + 4, 20)?;
        }
        put_u16(bytes, at + 4, 20)?;
        put_u32(bytes, at + 38, 0)?;
        let central_flags = get_u16(bytes, at + 8).ok_or_else(|| Error::Write("short ZIP entry".into()))? | 0x0800;
        let local_flags = get_u16(bytes, local + 6).ok_or_else(|| Error::Write("short ZIP local header".into()))? | 0x0800;
        put_u16(bytes, at + 8, central_flags)?;
        put_u16(bytes, local + 6, local_flags)?;
        at = next;
    }
    if at != central_end {
        return Err(Error::Write("invalid ZIP central directory size".into()));
    }
    Ok(())
}

#[cfg(test)]
mod finish_tests {
    use super::*;

    #[test]
    fn legacy_ascii_output_requires_the_header_patching_finish_path() {
        let mut legacy = Writer::legacy_utf8();
        legacy.add("a.txt", b"ordinary text", Compression::Stored).unwrap();
        assert!(matches!(legacy.finish_into(), Err(Error::Write(message))
            if message == "legacy UTF-8 output requires Writer::finish"));

        let mut legacy = Writer::legacy_utf8();
        legacy.add("a.txt", b"ordinary text", Compression::Stored).unwrap();
        let bytes = legacy.finish().unwrap();
        assert_eq!(get_u16(&bytes, 6).unwrap() & 0x0800, 0x0800);

        let mut ordinary = Writer::to_writer(Cursor::new(Vec::new()));
        ordinary.add("a.txt", b"ordinary text", Compression::Stored).unwrap();
        let bytes = ordinary.finish_into().unwrap().into_inner();
        let mut archive = crate::Archive::open(&bytes, crate::Limits { max_entries: 1, max_total_bytes: 32 }).unwrap();
        assert_eq!(archive.read("a.txt", 32).unwrap().unwrap(), b"ordinary text");
    }
}

#[cfg(test)]
mod failed_destination {
    use super::*;

    /// A destination whose call number `fail_at` fails, by an error or, for a write, by taking no bytes. Later calls succeed
    /// and are counted.
    struct FailsOnce {
        fail_at: usize,
        takes_no_bytes: bool,
        calls: usize,
        calls_after_the_failure: usize,
        bytes: Cursor<Vec<u8>>,
    }

    impl FailsOnce {
        fn new(fail_at: usize, takes_no_bytes: bool) -> Self {
            Self { fail_at, takes_no_bytes, calls: 0, calls_after_the_failure: 0, bytes: Cursor::new(Vec::new()) }
        }

        /// Counts a call, and says whether it is the one that fails.
        fn fails(&mut self) -> bool {
            self.calls_after_the_failure += usize::from(self.calls > self.fail_at);
            self.calls += 1;
            self.calls - 1 == self.fail_at
        }
    }

    impl Write for FailsOnce {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            match self.fails() {
                true if self.takes_no_bytes => Ok(0),
                true => Err(io::ErrorKind::StorageFull.into()),
                false => self.bytes.write(bytes),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.fails() { Err(io::ErrorKind::StorageFull.into()) } else { Ok(()) }
        }
    }

    impl Seek for FailsOnce {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            if self.fails() { Err(io::ErrorKind::StorageFull.into()) } else { self.bytes.seek(to) }
        }
    }

    /// Writes an archive to `destination`, going on after an entry that failed.
    fn archive<W: Write + Seek>(destination: W) -> Result<W, Error> {
        let mut writer = Writer::to_writer(destination);
        let results = [
            writer.add("stored", b"plain", Compression::Stored),
            writer.add_directory("folder"),
            writer.add("deflated", &[7; 256], Compression::Deflated),
            writer.add_with("streamed", Compression::Deflated, |out| out.write_all(b"generated")),
        ];
        if let Some(first) = results.iter().position(Result::is_err) {
            assert!(results[first..].iter().all(Result::is_err), "an entry after one that failed is refused");
        }
        writer.finish_into()
    }

    #[test]
    fn a_destination_that_failed_gets_no_more_calls() {
        let mut whole = FailsOnce::new(usize::MAX, false);
        archive(&mut whole).unwrap();

        for takes_no_bytes in [false, true] {
            for fail_at in 0..whole.calls {
                let mut destination = FailsOnce::new(fail_at, takes_no_bytes);
                assert!(matches!(archive(&mut destination), Err(Error::Write(_))), "call {fail_at}");
                assert_eq!(destination.calls_after_the_failure, 0, "call {fail_at} failed, takes no bytes: {takes_no_bytes}");
            }
        }
    }

    /// A destination that interrupts every write once.
    struct Interrupts {
        interrupted: bool,
        bytes: Cursor<Vec<u8>>,
    }

    impl Write for Interrupts {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.interrupted = !self.interrupted;
            if self.interrupted { Err(io::ErrorKind::Interrupted.into()) } else { self.bytes.write(bytes) }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for Interrupts {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.bytes.seek(to)
        }
    }

    #[test]
    fn an_interrupted_write_is_made_again() {
        let expected = archive(Cursor::new(Vec::new())).unwrap().into_inner();
        let written = archive(Interrupts { interrupted: false, bytes: Cursor::new(Vec::new()) }).unwrap();
        assert_eq!(written.bytes.into_inner(), expected);
    }
}

#[cfg(test)]
mod streaming_rollback {
    use super::*;
    use crate::{SeekableArchive, SeekableLimits};
    #[test]
    fn failed_entry_can_be_retried_and_earlier_entries_remain_readable() {
        let mut archive = Writer::new();
        archive.add("one", b"finished", Compression::Stored).unwrap();
        let failure = archive.add_with("two", Compression::Deflated, |out| {
            out.write_all(b"partial")?;
            Err(std::io::Error::other("encoder failed"))
        });
        assert!(failure.is_err());
        archive.add_with("two", Compression::Deflated, |out| out.write_all(b"retried")).unwrap();
        let limits = SeekableLimits { max_entries: 2, max_metadata_bytes: 1 << 20, max_total_bytes: 1024 };
        let mut read = SeekableArchive::open(Cursor::new(archive.finish().unwrap()), limits).unwrap();
        assert_eq!(read.read("one", 128).unwrap().as_deref(), Some(b"finished".as_slice()));
        assert_eq!(read.read("two", 128).unwrap().as_deref(), Some(b"retried".as_slice()));
    }
}
