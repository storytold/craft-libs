//! Reading a package: every part up front ([`Package`]) or on demand ([`LazyPackage`]).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek};
use std::sync::Arc;

use craft_xml::{El, Options};
use craft_zip::{SeekableArchive, StoredRange};

use crate::name::{normalize, rels_path};
use crate::rels::{ContentTypes, Rels, targets_of};
use crate::{Error, Limits, Oversized};

type Zip<'a> = craft_zip::Archive<'a>;

/// The archive, its declared entry count checked before it is indexed. `max_total` is the
/// archive's own total; a reader that keeps its own counts passes `u64::MAX`.
fn open_zip<'a>(bytes: &'a [u8], limits: &Limits, max_total: u64) -> Result<Zip<'a>, Error> {
    let zip = craft_zip::Archive::open(bytes, craft_zip::Limits { max_entries: limits.max_entries as u64, max_total_bytes: max_total })
        .map_err(crate::zip_error)?;
    // `zip` keeps one entry of a repeated name. Part names are compared by spelling rules this
    // crate applies itself (see `Package::new`); an exact repeat is noted, as other spellings are.
    if zip.has_duplicate_names() {
        log::warn!("opc: the archive repeats an entry name; one of the entries is read");
    }
    Ok(zip)
}

/// Every entry that can be a part, as (index, name). Part names are a virtual namespace, never
/// joined to a filesystem path, so a legacy writer's leading `/` is no hazard and its part stays
/// readable; names with traversal components (`..`, a drive prefix, a NUL) are left out
/// ([`craft_zip::Archive::virtual_entry_name`]).
fn entries(zip: &mut impl Entries) -> Result<Vec<(usize, String)>, Error> {
    let mut out = Vec::new();
    for index in 0..zip.count() {
        if let Some(name) = zip.name(index).map_err(crate::zip_error)? {
            out.push((index, name));
        }
    }
    Ok(out)
}

/// A part name as stored: `\` as `/` (code that splits paths on `/` must not meet a `\`), no
/// leading `/`.
fn stored_name(name: &str) -> String {
    name.replace('\\', "/").trim_start_matches('/').to_string()
}

/// The inflated parts of a package, within [`Limits`]. Shared, so a part the caller keeps as it
/// is (a picture, an embedded object) is handed over rather than copied.
#[derive(Clone, Debug, Default)]
pub struct Package {
    files: BTreeMap<String, Arc<Vec<u8>>>,
    /// Lowercased part name → its stored spelling: part names are case-insensitive (ECMA-376
    /// Part 2 §6.2.2.3), so every spelling is one part.
    lower: HashMap<String, String>,
    /// Names of the entries the archive could not produce, in archive order.
    skipped: Vec<String>,
}

impl Package {
    /// Inflates every part.
    ///
    /// An entry the archive cannot produce (a failed checksum, an unknown method) is left out
    /// with a logged warning, and what it inflated is charged to [`Limits::max_work`]: an entry
    /// inflates in full before its checksum is compared, so failed entries would otherwise
    /// inflate without limit. A part over a limit refuses the package or is left out
    /// ([`Limits::oversized`]).
    pub fn open(bytes: &[u8], limits: &Limits) -> Result<Package, Error> {
        // This reader keeps its own two counts (bytes kept, bytes inflated), so the archive's is
        // not used.
        let mut zip = open_zip(bytes, limits, u64::MAX)?;
        let skip = limits.oversized == Oversized::Skip;
        let mut files = BTreeMap::new();
        let mut skipped = Vec::new();
        let (mut total, mut work) = (0u64, 0u64);
        let entries = entries(&mut zip)?;
        for (i, (index, entry)) in entries.iter().enumerate() {
            if skip && work >= limits.max_work {
                log::warn!("opc: decompression budget spent; skipping the remaining {} entries", entries.len().saturating_sub(i));
                break;
            }
            if entry.ends_with('/') {
                continue;
            }
            let name = stored_name(entry);
            let size = zip.virtual_entry_size(*index).ok().flatten().unwrap_or(0);
            if size > limits.max_part {
                if skip {
                    log::warn!("opc: skipping oversized part {name} ({size} bytes)");
                    continue;
                }
                return Err(Error::PartTooLarge { part: name, limit: limits.max_part });
            }
            let left = limits.max_total.saturating_sub(total).min(limits.max_work.saturating_sub(work));
            let room = limits.max_part.min(left);
            if size > room {
                // It fits the part limit but not what is left: refused before inflating anything.
                if skip {
                    log::warn!("opc: part {name} exceeds size limits; skipped");
                    continue;
                }
                return Err(Error::PackageTooLarge { limit: limits.max_total.min(limits.max_work) });
            }
            match zip.read_virtual_index(*index, room) {
                Ok(Some(buf)) => {
                    work = work.saturating_add(buf.len() as u64);
                    total = total.saturating_add(buf.len() as u64);
                    files.insert(name, Arc::new(buf));
                }
                Ok(None) => {}
                // A damaged entry, or one that inflates past the size it declares: left out and
                // charged what it may have inflated, its declared size (the read stops one byte
                // past it).
                Err(e) => {
                    work = work.saturating_add(size);
                    log::warn!("opc: zip entry {name} unreadable: {e}");
                    skipped.push(name);
                }
            }
        }
        Ok(Package::new(files, skipped))
    }

    /// A package from parts already in memory (a Flat OPC file, a converted document), by part
    /// name.
    pub fn from_parts(files: BTreeMap<String, Vec<u8>>) -> Package {
        Package::new(files.into_iter().map(|(name, bytes)| (stored_name(&name), Arc::new(bytes))).collect(), Vec::new())
    }

    fn new(mut files: BTreeMap<String, Arc<Vec<u8>>>, skipped: Vec<String>) -> Package {
        let mut lower: HashMap<String, String> = HashMap::new();
        let mut collides = false;
        for name in files.keys() {
            match lower.entry(name.to_ascii_lowercase()) {
                Entry::Occupied(_) => collides = true,
                Entry::Vacant(v) => {
                    v.insert(name.clone());
                }
            }
        }
        if !collides {
            return Package { files, lower, skipped };
        }
        // Entries whose names differ only in case are one part, so every spelling of the name
        // reaches the same stored entry. The spelling kept is the one a relationship names, so
        // the part the document points at is the one read; the first in byte order only when no
        // relationship names any of them.
        let mut named = HashSet::new();
        for (name, bytes) in &files {
            targets_of(name, bytes, |t| {
                named.insert(t);
            });
        }
        for name in files.keys().rev().filter(|n| named.contains(n.as_str())) {
            lower.insert(name.to_ascii_lowercase(), name.clone());
        }
        let before = files.len();
        files.retain(|name, _| lower.get(&name.to_ascii_lowercase()) == Some(name));
        let dropped = before.saturating_sub(files.len());
        log::warn!("opc: {dropped} zip entries are other spellings of parts already read; they are left out");
        Package { files, lower, skipped }
    }

    /// The entries of the archive that could not be read and were left out, by name.
    pub fn skipped(&self) -> &[String] {
        &self.skipped
    }

    /// The bytes of all its parts.
    pub fn size(&self) -> u64 {
        self.files.values().map(|f| f.len() as u64).sum()
    }

    /// Every part name as stored, in byte order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The stored spelling of part `name` (leading `/` ignored; case-insensitive).
    pub fn canonical(&self, name: &str) -> Option<&str> {
        self.lower.get(&normalize(name)).map(String::as_str)
    }

    /// Part bytes by name (leading `/` ignored; case-insensitive).
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.get_shared(name).map(|v| v.as_slice())
    }

    /// [`Package::get`], as the shared bytes themselves: a part the caller keeps whole then
    /// costs no copy.
    pub fn get_shared(&self, name: &str) -> Option<&Arc<Vec<u8>>> {
        self.canonical(name).and_then(|n| self.files.get(n))
    }

    /// Part `name` as XML, read with `options` (which carry the caller's limits and its choice
    /// of names and strictness). `Ok(None)` when there is no such part.
    pub fn xml(&self, name: &str, options: &Options) -> Result<Option<El>, Error> {
        match self.get(name) {
            Some(b) => options.parse(b).map(Some).map_err(|error| Error::Xml { part: name.to_string(), error }),
            None => Ok(None),
        }
    }

    /// The relationships of `part` (from `dir/_rels/name.rels`); those of the package itself
    /// for `""`. Internal targets name the part as stored, so a part reached under several
    /// spellings is one part. A missing or unreadable relationships part gives none.
    pub fn rels(&self, part: &str) -> Rels {
        match self.get(&rels_path(part)) {
            Some(bytes) => Rels::parse_in(bytes, part, |n| self.canonical(n).map(str::to_string)),
            None => Rels::default(),
        }
    }

    /// `[Content_Types].xml`.
    pub fn content_types(&self) -> ContentTypes {
        self.get("[Content_Types].xml").map(ContentTypes::parse).unwrap_or_default()
    }
}

/// What the on-demand readers need of an archive, in memory ([`craft_zip::Archive`]) or read
/// from a file ([`craft_zip::SeekableArchive`]).
trait Entries {
    fn count(&self) -> usize;
    fn name(&mut self, index: usize) -> Result<Option<String>, craft_zip::Error>;
    fn size(&mut self, index: usize) -> Result<Option<u64>, craft_zip::Error>;
    fn read(&mut self, index: usize, max: u64) -> Result<Option<Vec<u8>>, craft_zip::Error>;
}

impl Entries for Zip<'_> {
    fn count(&self) -> usize {
        self.len()
    }
    fn name(&mut self, index: usize) -> Result<Option<String>, craft_zip::Error> {
        self.virtual_entry_name(index)
    }
    fn size(&mut self, index: usize) -> Result<Option<u64>, craft_zip::Error> {
        self.virtual_entry_size(index)
    }
    fn read(&mut self, index: usize, max: u64) -> Result<Option<Vec<u8>>, craft_zip::Error> {
        self.read_virtual_index(index, max)
    }
}

impl<R: Read + Seek> Entries for SeekableArchive<R> {
    fn count(&self) -> usize {
        self.len()
    }
    fn name(&mut self, index: usize) -> Result<Option<String>, craft_zip::Error> {
        self.virtual_entry_name(index)
    }
    fn size(&mut self, index: usize) -> Result<Option<u64>, craft_zip::Error> {
        self.virtual_entry_size(index)
    }
    fn read(&mut self, index: usize, max: u64) -> Result<Option<Vec<u8>>, craft_zip::Error> {
        self.read_virtual_index(index, max)
    }
}

/// The reading rules [`LazyPackage`] and [`SeekablePackage`] share: part names, limits and the
/// running total.
struct OnDemand<Z> {
    zip: Z,
    /// Normalized part name → entry index and name (the first entry of a name).
    names: HashMap<String, (usize, String)>,
    total: u64,
    limits: Limits,
}

impl<Z: Entries> OnDemand<Z> {
    fn new(mut zip: Z, limits: &Limits) -> Result<OnDemand<Z>, Error> {
        let mut names = HashMap::new();
        for (index, n) in entries(&mut zip)? {
            names.entry(normalize(&n)).or_insert((index, n));
        }
        Ok(OnDemand { zip, names, total: 0, limits: *limits })
    }

    fn names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.names.keys().map(String::as_str).collect();
        v.sort_unstable();
        v
    }

    fn index(&self, part: &str) -> Option<usize> {
        self.names.get(&normalize(part)).map(|(index, _)| *index)
    }

    fn has(&self, part: &str) -> bool {
        self.names.contains_key(&normalize(part))
    }

    fn canonical(&self, name: &str) -> Option<String> {
        self.names.get(&normalize(name)).map(|(_, n)| n.trim_start_matches('/').replace('\\', "/"))
    }

    fn read_optional_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, Error> {
        let before = self.total;
        let read = self.read_limited(part, maximum);
        if let Err(Error::Zip(_)) = &read {
            self.total = before.saturating_add(maximum.min(self.limits.max_part).saturating_add(1)).min(self.limits.max_total);
        }
        read
    }

    fn read_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, Error> {
        let maximum = maximum.min(self.limits.max_part);
        let Some(index) = self.index(part) else {
            return Ok(None);
        };
        let size = self.zip.size(index).ok().flatten().unwrap_or(0);
        if size > maximum {
            return Err(Error::PartTooLarge { part: part.to_string(), limit: maximum });
        }
        let remaining = self.limits.max_total.saturating_sub(self.total);
        if size > remaining {
            self.total = self.limits.max_total;
            return Err(Error::PackageTooLarge { limit: self.limits.max_total });
        }
        match self.zip.read(index, maximum.min(remaining)) {
            Ok(Some(out)) => {
                self.total = self.total.saturating_add(out.len() as u64);
                Ok(Some(out))
            }
            Ok(None) => Ok(None),
            // Damaged, or inflating past the size it declares.
            Err(e) => {
                self.total = self.limits.max_total;
                Err(Error::Zip(format!("{part}: {e}")))
            }
        }
    }

    fn read_xml(&mut self, part: &str, options: &Options) -> Result<Option<El>, Error> {
        match self.read_limited(part, self.limits.max_part)? {
            Some(b) => options.parse(&b).map(Some).map_err(|error| Error::Xml { part: part.to_string(), error }),
            None => Ok(None),
        }
    }

    fn rels(&mut self, part: &str) -> Result<Rels, Error> {
        let Some(bytes) = self.read_limited(&rels_path(part), self.limits.max_part)? else { return Ok(Rels::default()) };
        Ok(Rels::parse_in(&bytes, part, |n| self.has(n).then(|| n.to_string())))
    }
}

/// A package whose parts are inflated when they are asked for, against a running total: for a
/// reader that needs a few parts of a large file, or one part at a time.
pub struct LazyPackage<'a> {
    inner: OnDemand<Zip<'a>>,
}

impl<'a> LazyPackage<'a> {
    /// Indexes the archive. Nothing is inflated; [`Limits::max_work`] and
    /// [`Limits::oversized`] are not used.
    pub fn open(bytes: &'a [u8], limits: &Limits) -> Result<LazyPackage<'a>, Error> {
        // This reader keeps its own count, which a failed read spends (see `read_limited`).
        let zip = open_zip(bytes, limits, u64::MAX)?;
        Ok(LazyPackage { inner: OnDemand::new(zip, limits)? })
    }

    /// Every part's normalized name ([`normalize`]), sorted.
    pub fn names(&self) -> Vec<&str> {
        self.inner.names()
    }

    pub fn has(&self, part: &str) -> bool {
        self.inner.has(part)
    }

    /// The stored spelling of part `name` (leading `/` ignored; case-insensitive), as
    /// [`Package::canonical`] gives it: for a writer that keeps the package's part names.
    pub fn canonical(&self, name: &str) -> Option<String> {
        self.inner.canonical(name)
    }

    /// Bytes charged to [`Limits::max_total`] so far. It is the whole of it once a read has
    /// failed: see [`LazyPackage::read_limited`].
    pub fn spent(&self) -> u64 {
        self.inner.total
    }

    /// A part's bytes, up to [`Limits::max_part`]; `Ok(None)` when it doesn't exist.
    pub fn read(&mut self, part: &str) -> Result<Option<Vec<u8>>, Error> {
        self.inner.read_limited(part, self.inner.limits.max_part)
    }

    /// A part the reader can do without (the caller warns and goes on when it fails). A read
    /// that fails part-way is charged this part's whole allowance (`maximum`, and the byte that
    /// detects an overrun) instead of ending the package's: the decompression work stays
    /// bounded, and the parts read after it still open.
    pub fn read_optional_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, Error> {
        self.inner.read_optional_limited(part, maximum)
    }

    /// A part's bytes, up to `maximum` (and [`Limits::max_part`]): for a small metadata part
    /// that must not expand to the general limit.
    ///
    /// A read that fails or overruns spends the whole of [`Limits::max_total`]: it has already
    /// cost decompression work the total never saw, and a loop over many broken parts must not
    /// pay it again and again. Every later read is then a cheap error.
    pub fn read_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, Error> {
        self.inner.read_limited(part, maximum)
    }

    /// Part `name` as XML, read with `options`. `Ok(None)` when there is no such part.
    pub fn read_xml(&mut self, part: &str, options: &Options) -> Result<Option<El>, Error> {
        self.inner.read_xml(part, options)
    }

    /// The relationships of `part`. A missing or unparseable relationships part gives none; one
    /// that cannot be inflated is the error.
    pub fn rels(&mut self, part: &str) -> Result<Rels, Error> {
        self.inner.rels(part)
    }
}

/// [`LazyPackage`] read from a file (any `Read + Seek`) instead of bytes in memory: only the
/// archive's index and the parts asked for are read, so a package larger than memory opens.
/// Parts stored without compression can also be read in place: [`SeekablePackage::stored_range`].
///
/// The same limits, part names and running total as [`LazyPackage`] apply, and its reads fail in
/// the same ways but one, where this reader is stricter: a part that ends before the size its
/// entry declares is refused as damaged, even when its checksum matches what it holds, where
/// [`LazyPackage`] returns the shorter bytes. Like any damaged part, it ends the running total,
/// so the parts read after it fail too; [`SeekablePackage::read_optional_limited`] charges only
/// that part's allowance.
pub struct SeekablePackage<R: Read + Seek> {
    inner: OnDemand<SeekableArchive<R>>,
}

impl<R: Read + Seek> SeekablePackage<R> {
    /// Indexes the archive. Nothing is inflated; [`Limits::max_work`] and [`Limits::oversized`]
    /// are not used.
    ///
    /// `max_index_bytes` is how far from the end of the file the central directory may start: an
    /// archive whose index lies further back is refused. It is not one total for the whole open:
    /// - before the index is parsed, [`craft_zip::check_entry_count_seekable`] reads the end
    ///   records: the file's last 64 KiB and 22 bytes, then for each end record found there at
    ///   most 64 KiB more where it points (a ZIP64 end record, or the central directory's first
    ///   signature);
    /// - each parse of the index reads at most twice `max_index_bytes`
    ///   ([`craft_zip::MetadataReader`]);
    /// - an archive that repeats an entry name is parsed twice, with a scan of at most
    ///   `max_index_bytes` of index records between the two.
    pub fn open(reader: R, limits: &Limits, max_index_bytes: u64) -> Result<SeekablePackage<R>, Error> {
        let seekable =
            craft_zip::SeekableLimits { max_entries: limits.max_entries as u64, max_metadata_bytes: max_index_bytes, max_total_bytes: u64::MAX };
        // This reader keeps its own count, as `LazyPackage` does.
        let zip = SeekableArchive::open(reader, seekable).map_err(crate::zip_error)?;
        if zip.has_duplicate_names() {
            log::warn!("opc: the archive repeats an entry name; one of the entries is read");
        }
        Ok(SeekablePackage { inner: OnDemand::new(zip, limits)? })
    }

    /// Every part's normalized name ([`normalize`]), sorted.
    pub fn names(&self) -> Vec<&str> {
        self.inner.names()
    }

    pub fn has(&self, part: &str) -> bool {
        self.inner.has(part)
    }

    /// The stored spelling of part `name`: [`LazyPackage::canonical`].
    pub fn canonical(&self, name: &str) -> Option<String> {
        self.inner.canonical(name)
    }

    /// Bytes charged to [`Limits::max_total`] so far: [`LazyPackage::spent`].
    pub fn spent(&self) -> u64 {
        self.inner.total
    }

    /// A part's bytes, up to [`Limits::max_part`]: [`LazyPackage::read`].
    pub fn read(&mut self, part: &str) -> Result<Option<Vec<u8>>, Error> {
        self.inner.read_limited(part, self.inner.limits.max_part)
    }

    /// A part the reader can do without: [`LazyPackage::read_optional_limited`].
    pub fn read_optional_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, Error> {
        self.inner.read_optional_limited(part, maximum)
    }

    /// A part's bytes, up to `maximum`: [`LazyPackage::read_limited`].
    pub fn read_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, Error> {
        self.inner.read_limited(part, maximum)
    }

    /// Part `name` as XML: [`LazyPackage::read_xml`].
    pub fn read_xml(&mut self, part: &str, options: &Options) -> Result<Option<El>, Error> {
        self.inner.read_xml(part, options)
    }

    /// The relationships of `part`: [`LazyPackage::rels`].
    pub fn rels(&mut self, part: &str) -> Result<Rels, Error> {
        self.inner.rels(part)
    }

    /// Where part `name` lies in the file, when it is stored without compression or encryption:
    /// a reader can then read or seek within it in place, without holding the part in memory
    /// ([`craft_zip::SeekableArchive::stored_range`]). `Ok(None)` when there is no such part or
    /// it is compressed; read it with [`SeekablePackage::read`] then.
    ///
    /// Nothing is charged to [`Limits::max_total`]: the part is not inflated, and the range lies
    /// within the file. Its checksum is not verified either.
    ///
    /// The range describes the file as it was when this package opened it, and only that file:
    /// it holds only while the file is unchanged. A caller that rewrites or replaces the file (a
    /// save) must drop the ranges it has, reopen the package and ask again; the same offsets in a
    /// changed file, even one of the same length, can be other bytes.
    ///
    /// Read the range through a handle of its own (the file opened again), not one that shares
    /// its position with this package's reader: a cloned `File` shares it, so a seek the package
    /// makes between the player's seek and read would give the player bytes from elsewhere in the
    /// file, and nothing checks them. Positional reads on a shared handle don't avoid this on
    /// Windows, where they move the position too.
    pub fn stored_range(&mut self, part: &str) -> Result<Option<StoredRange>, Error> {
        let Some(index) = self.inner.index(part) else { return Ok(None) };
        self.inner.zip.stored_range(index).map_err(|e| Error::Zip(format!("{part}: {e}")))
    }

    /// Writes part `from` to `out` as entry `name`, as it is stored ([`craft_zip::Writer::copy_from`]).
    pub(crate) fn copy_part<W: std::io::Write + Seek>(&mut self, from: &str, out: &mut craft_zip::Writer<W>, name: &str) -> Result<(), Error> {
        let Some(index) = self.inner.index(from) else {
            return Err(Error::Write(format!("{name}: the source package has no part {from}")));
        };
        out.copy_from(&mut self.inner.zip, index, name).map_err(crate::zip_error)
    }
}

/// The first part whose declared size is over [`Limits::max_part`], with that size: for telling
/// the user which part made a package too large.
pub fn declared_oversized(bytes: &[u8], limits: &Limits) -> Option<(String, u64)> {
    let mut zip = open_zip(bytes, limits, u64::MAX).ok()?;
    entries(&mut zip)
        .ok()?
        .into_iter()
        .find_map(|(index, n)| zip.virtual_entry_size(index).ok().flatten().filter(|size| *size > limits.max_part).map(|size| (n, size)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip64_entry_count_sample;

    #[test]
    fn a_package_declaring_too_many_entries_is_refused_before_zip_reads_them() {
        let limits = Limits::new(20_000, 1 << 20, 1 << 20);
        let bomb = zip64_entry_count_sample(20_001);
        let refused = Some(Error::TooManyEntries { declared: 20_001, limit: 20_000 });
        assert_eq!(Package::open(&bomb, &limits).err(), refused);
        assert_eq!(LazyPackage::open(&bomb, &limits).err(), refused);
        assert!(declared_oversized(&bomb, &limits).is_none());
        // Within the limit, the same archive is the `zip` crate's to judge.
        assert!(!matches!(Package::open(&zip64_entry_count_sample(5), &limits), Err(Error::TooManyEntries { .. })));
    }
}
