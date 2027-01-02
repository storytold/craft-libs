//! An archive open for reading: entry-count guard, duplicate names, budgeted entry reads.

use std::borrow::Cow;
use std::io::{Cursor, Read};
use std::sync::Arc;

use crate::entry::{has_traversal_component, has_traversal_component_bytes, sanitize_path};
use crate::preflight::{ReadError, read_entry};
use crate::{Budget, Error, check_entry_count};

/// What an [`Archive`] refuses to exceed. Both numbers are the caller's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Most entries the archive may declare.
    pub max_entries: u64,
    /// Most bytes all the entries read from the archive may expand to together.
    pub max_total_bytes: u64,
}

/// A ZIP archive in memory. Nothing is decompressed until an entry is read.
///
/// A clone shares the parsed directory and the bytes, and carries a copy of the budget: a
/// caller that reads through a clone keeps its own count.
#[derive(Clone)]
pub struct Archive<'a> {
    zip: zip::ZipArchive<Cursor<Input<'a>>>,
    budget: Budget,
    duplicates: bool,
}

#[derive(Clone)]
enum Input<'a> {
    Borrowed(&'a [u8]),
    Owned(Arc<Vec<u8>>),
}

impl AsRef<[u8]> for Input<'_> {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Owned(bytes) => bytes.as_slice(),
        }
    }
}

const CENTRAL_HEADER: &[u8; 4] = b"PK\x01\x02";
const CENTRAL_HEADER_LEN: usize = 46;

/// The central directory headers that follow one another from `start`, counted up to `stop`.
fn count_central_headers(bytes: &[u8], start: u64, stop: usize) -> usize {
    let u16_at = |at: usize| bytes.get(at..at.checked_add(2)?).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let Ok(mut at) = usize::try_from(start) else { return 0 };
    let mut count = 0;
    while count < stop && bytes.get(at..).is_some_and(|b| b.starts_with(CENTRAL_HEADER)) {
        let (Some(name), Some(extra), Some(comment)) = (u16_at(at + 28), u16_at(at + 30), u16_at(at + 32)) else { break };
        count += 1;
        at = at.saturating_add(CENTRAL_HEADER_LEN + name + extra + comment);
    }
    count
}

impl<'a> Archive<'a> {
    /// Indexes `bytes`. The declared entry count is checked against
    /// [`Limits::max_entries`] before `zip` parses the central directory, and again after.
    pub fn open(bytes: &'a [u8], limits: Limits) -> Result<Self, Error> {
        Self::open_input(Input::Borrowed(bytes), limits)
    }

    fn open_input(input: Input<'a>, limits: Limits) -> Result<Self, Error> {
        check_entry_count(input.as_ref(), limits.max_entries)?;
        let bytes = input.clone();
        let zip = zip::ZipArchive::new(Cursor::new(input)).map_err(|e| Error::NotZip(e.to_string()))?;
        let found = zip.len() as u64;
        if found > limits.max_entries {
            return Err(Error::TooManyEntries { declared: found, limit: limits.max_entries });
        }
        // `zip` keeps one entry per name, so a directory with more headers than `zip` has entries
        // repeats a name.
        let duplicates = count_central_headers(bytes.as_ref(), zip.central_directory_start(), zip.len().saturating_add(1)) > zip.len();
        Ok(Archive { zip, budget: Budget::new("archive", limits.max_total_bytes), duplicates })
    }

    /// The number of distinct entry names.
    pub fn len(&self) -> usize {
        self.zip.len()
    }

    pub fn is_empty(&self) -> bool {
        self.zip.is_empty()
    }

    /// The name at `index`, copied on demand so callers can process hostile directories without
    /// retaining a second copy of every potentially large name. Names containing path-traversal
    /// components (`..`, absolute paths, Windows drive prefixes, null bytes) return `None`.
    pub fn entry_name(&mut self, index: usize) -> Result<Option<String>, Error> {
        if index >= self.zip.len() {
            return Ok(None);
        }
        let file = self.zip.by_index_raw(index).map_err(|error| Error::NotZip(error.to_string()))?;
        if has_traversal_component_bytes(file.name_raw()) {
            return Ok(None);
        }
        let name = file.name().map_err(|error| Error::NotZip(error.to_string()))?;
        if has_traversal_component(&name) {
            return Ok(None);
        }
        Ok(Some(name.into_owned()))
    }

    /// The name at `index`, copied on demand without path validation.
    pub fn raw_entry_name(&mut self, index: usize) -> Result<Option<String>, Error> {
        if index >= self.zip.len() {
            return Ok(None);
        }
        let file = self.zip.by_index_raw(index).map_err(|error| Error::NotZip(error.to_string()))?;
        let name = file.name().map_err(|error| Error::NotZip(error.to_string()))?;
        Ok(Some(name.into_owned()))
    }

    /// The name at `index` in a virtual namespace, for a format whose entry names are never
    /// joined to a filesystem path (OPC part names, for one): leading `/` and `\` removed, so a
    /// legacy writer's `/docProps/core.xml` is `docProps/core.xml`. Names that still contain
    /// traversal components (`..`, a drive prefix, a NUL) after that, and names that are not
    /// UTF-8, return `None`. A caller that extracts entries to disk uses [`Self::entry_name`].
    ///
    /// Only the central directory is read, so an entry whose local header is damaged still has
    /// a name here; reading it is what fails.
    pub fn virtual_entry_name(&mut self, index: usize) -> Result<Option<String>, Error> {
        let Ok(file) = self.zip.by_index_data(index) else {
            return Ok(None);
        };
        let raw = file.name_raw();
        let start = raw.iter().position(|b| *b != b'/' && *b != b'\\').unwrap_or(raw.len());
        if raw[start..].is_empty() || has_traversal_component_bytes(&raw[start..]) {
            return Ok(None);
        }
        // `zip` decodes a non-UTF-8 name as CP437, which would admit a name no writer spelled.
        let Ok(name) = std::str::from_utf8(raw) else { return Ok(None) };
        Ok(sanitize_path(name).map(str::to_string))
    }

    /// The size the entry at `index` declares, when it has a [`Self::virtual_entry_name`]. Like
    /// the name, it comes from the central directory alone.
    pub fn virtual_entry_size(&mut self, index: usize) -> Result<Option<u64>, Error> {
        if self.virtual_entry_name(index)?.is_none() {
            return Ok(None);
        }
        let file = self.zip.by_index_data(index).map_err(|error| Error::NotZip(error.to_string()))?;
        Ok(Some(file.size()))
    }

    /// Whether the entry at `index` is a directory: a name ending in `/` or `\`, a Unix directory
    /// mode from a Unix or macOS host, or the MS-DOS directory bit from an MS-DOS, NTFS or VFAT
    /// host. For any other host only the name counts.
    pub fn entry_is_dir(&mut self, index: usize) -> Result<Option<bool>, Error> {
        if index >= self.zip.len() {
            return Ok(None);
        }
        let file = self.zip.by_index_raw(index).map_err(|error| Error::NotZip(error.to_string()))?;
        if crate::entry::has_traversal_component_bytes(file.name_raw()) {
            return Ok(None);
        }
        Ok(Some(crate::entry::zip_file_is_dir(&file)))
    }

    /// Whether the entry at `index` is a symbolic link according to its Unix mode bits.
    pub fn entry_is_symlink(&mut self, index: usize) -> Result<Option<bool>, Error> {
        if index >= self.zip.len() {
            return Ok(None);
        }
        let file = self.zip.by_index_raw(index).map_err(|error| Error::NotZip(error.to_string()))?;
        if crate::entry::has_traversal_component_bytes(file.name_raw()) {
            return Ok(None);
        }
        Ok(Some(file.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000)))
    }

    /// Declared decoded and compressed sizes at `index`, without name lookup.
    pub fn entry_sizes(&mut self, index: usize) -> Result<Option<(u64, u64)>, Error> {
        if index >= self.zip.len() {
            return Ok(None);
        }
        let file = self.zip.by_index_raw(index).map_err(|e| Error::NotZip(e.to_string()))?;
        if has_traversal_component_bytes(file.name_raw()) {
            return Ok(None);
        }
        Ok(Some((file.size(), file.compressed_size())))
    }

    /// Do two entries share a name? `zip` then keeps one of them, and which one a writer meant
    /// is not known: a format that must not guess refuses the archive.
    pub fn has_duplicate_names(&self) -> bool {
        self.duplicates
    }

    /// Whether any entry in the archive contains path-traversal components (`..`, absolute paths,
    /// Windows drive prefixes, null bytes).
    pub fn has_traversal_component(&self) -> bool {
        self.zip.file_names_raw().any(has_traversal_component_bytes)
    }

    /// Do two entries' compressed data ranges overlap? A format that stores many files in one
    /// archive can refuse aliases so one payload cannot be expanded and retained repeatedly.
    pub fn has_overlapping_files(&mut self) -> Result<bool, Error> {
        self.zip.has_overlapping_files().map_err(|e| Error::NotZip(e.to_string()))
    }

    /// The entry names in the archive's order, folders included. A name that is not UTF-8 is
    /// read as code page 437. Names containing path-traversal components are omitted.
    pub fn names(&self) -> impl Iterator<Item = Cow<'_, str>> {
        self.zip.file_names().filter_map(Result::ok).filter(|name| !has_traversal_component(name))
    }

    /// Is there an entry `name` (exactly as stored)? Paths containing traversal components
    /// return `false`.
    pub fn contains(&self, name: &str) -> bool {
        if has_traversal_component(name) {
            return false;
        }
        self.zip.index_for_name(name).is_some()
    }

    /// The size entry `name` declares. It is a claim, not a measurement.
    pub fn declared_size(&mut self, name: &str) -> Option<u64> {
        if has_traversal_component(name) {
            return None;
        }
        let index = self.zip.index_for_name(name)?;
        self.zip.by_index_raw(index).ok().map(|f| f.size())
    }

    /// The size entry `name` takes in the archive, compressed. With [`Archive::declared_size`] it
    /// gives the compression ratio the entry claims.
    pub fn compressed_size(&mut self, name: &str) -> Option<u64> {
        if has_traversal_component(name) {
            return None;
        }
        let index = self.zip.index_for_name(name)?;
        self.zip.by_index_raw(index).ok().map(|f| f.compressed_size())
    }

    /// Is `name` stored without compression? The answer lets a format with in-memory source bytes
    /// apply an output-size cap to compressed entries while bounding stored reads by source size.
    pub fn is_stored(&mut self, name: &str) -> Option<bool> {
        if has_traversal_component(name) {
            return None;
        }
        let index = self.zip.index_for_name(name)?;
        self.zip.by_index_raw(index).ok().map(|f| f.compression() == zip::CompressionMethod::Stored)
    }

    /// The first `n` bytes of entry `name` (all of it when it is shorter), or `None` when there
    /// is no such entry: for telling a file by its signature without inflating it. The bytes are
    /// charged to the total; a total with less left than the bytes wanted refuses before reading.
    ///
    /// The entry's checksum is not checked: it covers the whole entry.
    pub fn read_head(&mut self, name: &str, n: usize) -> Result<Option<Vec<u8>>, Error> {
        if has_traversal_component(name) {
            return Ok(None);
        }
        let Some(index) = self.zip.index_for_name(name) else { return Ok(None) };
        let entry = |msg: String| Error::Entry { name: name.to_string(), msg };
        let f = self.zip.by_index(index).map_err(|e| entry(e.to_string()))?;
        // Never more than the entry declares: a shorter entry costs only what it has.
        let want = (n as u64).min(f.size());
        if self.budget.remaining() < want {
            return Err(Error::BudgetSpent { name: name.to_string(), limit: self.budget.limit() });
        }
        let mut out = Vec::with_capacity(n.min(64 * 1024));
        f.take(want).read_to_end(&mut out).map_err(|e| entry(e.to_string()))?;
        self.budget.charge(out.len() as u64).map_err(|e| Error::BudgetSpent { name: name.to_string(), limit: e.limit })?;
        Ok(Some(out))
    }

    /// The bytes of entry `name`, or `None` when there is no such entry.
    ///
    /// The entry may declare, and expand to, at most `max` bytes, and at most what is left of
    /// [`Limits::max_total_bytes`]. An entry that expands past the size it declares is refused.
    /// Only the bytes of a read that succeeds are charged to the total.
    pub fn read(&mut self, name: &str, max: u64) -> Result<Option<Vec<u8>>, Error> {
        if has_traversal_component(name) {
            return Ok(None);
        }
        let Some(index) = self.zip.index_for_name(name) else { return Ok(None) };
        self.read_index_named(index, name, max)
    }

    /// Read the entry at `index` under the same size, checksum and aggregate budget
    /// rules as [`Self::read`], without repeating a decoded-name lookup. Entries containing
    /// path-traversal components return `None`.
    pub fn read_index(&mut self, index: usize, max: u64) -> Result<Option<Vec<u8>>, Error> {
        if index >= self.zip.len() {
            return Ok(None);
        }
        let Some(name) = self.entry_name(index)? else {
            return Ok(None);
        };
        self.read_index_named(index, &name, max)
    }

    /// Read the entry at `index` under the same size, checksum and budget rules as [`Self::read`],
    /// when it has a [`Self::virtual_entry_name`]; `None` otherwise.
    pub fn read_virtual_index(&mut self, index: usize, max: u64) -> Result<Option<Vec<u8>>, Error> {
        let Some(name) = self.virtual_entry_name(index)? else {
            return Ok(None);
        };
        self.read_at(index, &name, max).map(Some)
    }

    fn read_index_named(&mut self, index: usize, name: &str, max: u64) -> Result<Option<Vec<u8>>, Error> {
        if has_traversal_component(name) {
            return Ok(None);
        }
        self.read_at(index, name, max).map(Some)
    }

    /// The entry at `index`, whose name the caller has already checked; `name` is for errors.
    fn read_at(&mut self, index: usize, name: &str, max: u64) -> Result<Vec<u8>, Error> {
        let entry = |msg: String| Error::Entry { name: name.to_string(), msg };
        let f = self.zip.by_index(index).map_err(|e| entry(e.to_string()))?;
        let declared = f.size();
        match read_entry(f, declared, max, &mut self.budget) {
            Ok(data) => Ok(data),
            Err(ReadError::DeclaredTooLarge { limit, .. }) | Err(ReadError::Overrun { limit }) => {
                Err(Error::EntryTooLarge { name: name.to_string(), limit })
            }
            Err(ReadError::Budget(e)) => Err(Error::BudgetSpent { name: name.to_string(), limit: e.limit }),
            Err(ReadError::Io(e)) => Err(entry(e.to_string())),
        }
    }

    /// Visit the entry at an already selected virtual index, with the same name validation as
    /// [`Self::read_virtual_index`]. The remainder is drained before returning the callback's
    /// value, so stopping early cannot bypass size or checksum validation.
    pub fn with_virtual_index_reader<T>(
        &mut self,
        index: usize,
        max: u64,
        read: impl FnOnce(&mut dyn std::io::BufRead) -> T,
    ) -> Result<Option<T>, Error> {
        let Some(name) = self.virtual_entry_name(index)? else { return Ok(None) };
        let entry = |msg: String| Error::Entry { name: name.to_string(), msg };
        let file = self.zip.by_index(index).map_err(|e| entry(e.to_string()))?;
        let declared = file.size();
        if declared > max {
            return Err(Error::EntryTooLarge { name: name.to_string(), limit: max });
        }
        let remaining = self.budget.remaining();
        if declared > remaining {
            return Err(Error::BudgetSpent { name: name.to_string(), limit: self.budget.limit() });
        }
        // One byte past the declared size distinguishes an exact boundary from an overrun.
        let allowance = declared.saturating_add(1);
        let mut source = std::io::BufReader::new(file.take(allowance));
        let mut visitor = EntryReader { inner: &mut source, failed: false };
        let result = read(&mut visitor);
        let end = std::io::copy(&mut visitor, &mut std::io::sink());
        let actual = allowance - source.get_ref().limit();
        self.budget.charge(actual.min(remaining)).map_err(|e| Error::BudgetSpent { name: name.to_string(), limit: e.limit })?;
        if actual > declared {
            return Err(Error::EntryTooLarge { name: name.to_string(), limit: declared });
        }
        end.map_err(|error| entry(error.to_string()))?;
        if actual != declared {
            return Err(entry(format!("expected {declared} bytes, read {actual}")));
        }
        Ok(Some(result))
    }

    /// The total budget: what the entries read so far have used, and what is left.
    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    /// The total budget, for a caller with its own charging rule (charging a failed read, say).
    pub fn budget_mut(&mut self) -> &mut Budget {
        &mut self.budget
    }
}

impl Archive<'static> {
    /// Indexes owned bytes without copying them. Clones share the backing storage.
    pub fn open_owned(bytes: Vec<u8>, limits: Limits) -> Result<Self, Error> {
        Self::open_input(Input::Owned(Arc::new(bytes)), limits)
    }
}

// A callback may keep a parser result of its own, but cannot discard a ZIP read failure.
struct EntryReader<R> {
    inner: R,
    failed: bool,
}

impl<R: std::io::BufRead> std::io::BufRead for EntryReader<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.failed {
            return Err(std::io::Error::other("the ZIP entry reader already failed"));
        }
        self.inner.fill_buf().inspect_err(|error| {
            self.failed = error.kind() != std::io::ErrorKind::Interrupted;
        })
    }

    fn consume(&mut self, amount: usize) {
        self.inner.consume(amount);
    }
}

impl<R: std::io::BufRead> Read for EntryReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        use std::io::BufRead as _;
        if buffer.is_empty() {
            return Ok(0);
        }
        let count = self.fill_buf()?.read(buffer)?;
        self.consume(count);
        Ok(count)
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;

    #[test]
    fn named_read_preserves_entry_error_for_a_corrupt_local_header() {
        let mut writer = crate::Writer::new();
        writer.add("a", b"abc", crate::Compression::Stored).unwrap();
        let mut bytes = writer.finish().unwrap();
        bytes[0] = 0; // The central directory remains valid; the local signature does not.
        let mut archive = Archive::open(&bytes, Limits { max_entries: 1, max_total_bytes: 3 }).unwrap();
        assert!(matches!(archive.read("a", 3), Err(Error::Entry { name, .. }) if name == "a"));
        assert_eq!(archive.budget().remaining(), 3);
    }

    #[test]
    fn indexed_reads_charge_the_same_budget_and_enforce_entry_limits() {
        let mut writer = crate::Writer::new();
        writer.add("a", b"abc", crate::Compression::Stored).unwrap();
        writer.add("b", b"def", crate::Compression::Deflated).unwrap();
        let bytes = writer.finish().unwrap();
        let mut archive = Archive::open(&bytes, Limits { max_entries: 2, max_total_bytes: 5 }).unwrap();
        assert!(archive.read_index(0, 2).is_err());
        assert_eq!(archive.read_index(0, 3).unwrap().unwrap(), b"abc");
        assert!(archive.read_index(1, 3).is_err());
        assert_eq!(archive.read_index(2, 3).unwrap(), None);
        assert_eq!(archive.entry_sizes(0).unwrap(), Some((3, 3)));
        assert_eq!(archive.entry_sizes(2).unwrap(), None);
    }

    #[test]
    fn owned_storage_lives_until_last_archive_clone_is_dropped() {
        let bytes = crate::Writer::new().finish().unwrap();
        let bytes = Arc::new(bytes);
        let weak = Arc::downgrade(&bytes);
        let archive = Archive::open_input(Input::Owned(bytes), Limits { max_entries: 1, max_total_bytes: 1 }).unwrap();
        let clone = archive.clone();
        drop(archive);
        assert!(weak.upgrade().is_some());
        drop(clone);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn entry_is_symlink_reports_unix_symlink_entries() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_symlink("link", "/outside", zip::write::SimpleFileOptions::default()).unwrap();
        zip.start_file("file.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, b"ok").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let mut archive = Archive::open(&bytes, Limits { max_entries: 4, max_total_bytes: 16 }).unwrap();
        assert_eq!(archive.entry_is_symlink(0).unwrap(), Some(true));
        assert_eq!(archive.entry_is_symlink(1).unwrap(), Some(false));
        assert_eq!(archive.entry_is_symlink(2).unwrap(), None);
    }

    #[test]
    fn entry_is_dir_reads_directory_attributes_without_a_trailing_slash() {
        for (host, attributes, directory) in [(3, 0o040755 << 16, true), (0, 0x10, true), (3, 0o100644 << 16, false), (42, 0x10, false)] {
            let bytes = crate::entry::single_entry_with_attributes("x.wasm", host, attributes);
            let mut archive = Archive::open(&bytes, Limits { max_entries: 1, max_total_bytes: 1 }).unwrap();
            assert_eq!(archive.entry_is_dir(0).unwrap(), Some(directory), "host {host}, attributes {attributes:#x}");
        }
    }

    #[test]
    fn streaming_writer_supports_directories_and_custom_destinations() {
        let mut writer = crate::Writer::to_writer(Cursor::new(Vec::new()));
        writer.add_directory("resources/").unwrap();
        writer.add("resources/data.bin", b"1234", crate::Compression::Stored).unwrap();
        let bytes = writer.finish_into().unwrap().into_inner();
        let mut archive = Archive::open(&bytes, Limits { max_entries: 4, max_total_bytes: 16 }).unwrap();
        assert_eq!(archive.len(), 2);
        assert_eq!(archive.entry_is_dir(0).unwrap(), Some(true));
        assert_eq!(archive.entry_is_dir(1).unwrap(), Some(false));
        assert_eq!(archive.read("resources/data.bin", 16).unwrap().unwrap(), b"1234");
    }
}
