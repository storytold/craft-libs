//! Reading compound files ([MS-CFB] §2.2–2.6).

use crate::input::{Input, io_error};
use crate::{ENDOFCHAIN, Error, MAXREGSECT, MINI_SECTOR_SIZE, MINI_STREAM_CUTOFF, NOSTREAM, Result, compare_names, sniff};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, Write};
use std::sync::{Arc, Mutex, PoisonError};

/// Caps on what a file may ask the reader to allocate.
///
/// Everything else `open` allocates (FAT, mini FAT, mini stream) is bounded by the length of the
/// input itself: no chain can hold more sectors than the file has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest stream [`CompoundFile::read`] returns. Default 1 GiB.
    pub max_stream_size: u64,
    /// Most directory entries (128 bytes each in the file) `open` accepts. Default 1 048 576.
    pub max_dir_entries: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_stream_size: 1 << 30, max_dir_entries: 1 << 20 }
    }
}

/// Directory entry object type (§2.6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Root,
    Storage,
    Stream,
    /// Unallocated (type 0) or an unknown type.
    Unknown,
}

/// One directory entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// Class id of a storage.
    pub clsid: [u8; 16],
    pub state_bits: u32,
    /// FILETIME stamps (0 when not set).
    pub created: u64,
    pub modified: u64,
    /// First sector (regular or mini) of a stream; the mini stream's for the root.
    pub start: u32,
    pub size: u64,
    /// The storage this entry is a child of. `None` for the root and for entries the root's tree
    /// does not reach (unallocated entries, orphans).
    pub parent: Option<usize>,
    /// Child entries of a storage, in the in-order position of its sibling tree. For a well-formed
    /// file that is sorted by [`compare_names`]; the reader does not validate the tree's order, so
    /// a hostile file may give any order (lookups by name do not depend on it). Read-only after
    /// open: [`CompoundFile::child`] answers from an index built from this list and the entry names
    /// when the file is parsed, so changing either afterwards leaves the lookup stale.
    pub children: Vec<usize>,
    /// `children` sorted by [`compare_names`] (stable, so equal names keep their in-order
    /// position): [`CompoundFile::child`] binary-searches it instead of scanning every sibling,
    /// which made resolving every member of a wide storage quadratic.
    by_name: Vec<usize>,
    left: u32,
    right: u32,
    child: u32,
}

/// The followed part of one stream's sector chain.
#[derive(Debug)]
struct Chain {
    ids: Vec<u32>,
    /// Why nothing follows `ids`: the damage there, or `None` when the chain ends. The outer `None`
    /// means that more may follow.
    stop: Option<Option<Error>>,
}

/// Followed sector chains by their first sector.
#[derive(Debug, Default)]
struct Chains {
    by_start: HashMap<u32, Chain>,
    /// The sector numbers in `by_start`.
    held: usize,
}

impl Chains {
    /// Keeps `chain`. Forgets the others when they would hold more than `most` sector numbers
    /// together, which the chains of a sound file never do: each sector is in one chain.
    fn keep(&mut self, start: u32, mut chain: Chain, most: usize) {
        // A chain cut at its damage can have room for many more.
        chain.ids.shrink_to_fit();
        let before = self.by_start.remove(&start).map_or(0, |old| old.ids.len());
        self.held = self.held.saturating_sub(before).saturating_add(chain.ids.len());
        if self.held > most {
            self.by_start.clear();
            self.held = chain.ids.len();
        }
        self.by_start.insert(start, chain);
    }
}

/// A parsed compound file over borrowed bytes or an owned seekable input.
#[derive(Clone, Debug)]
pub struct CompoundFile<'a> {
    data: Input<'a>,
    limits: Limits,
    /// Major version: 3 (512-byte sectors) or 4 (4096-byte sectors).
    pub version: u16,
    /// Header CLSID (normally zero).
    pub header_clsid: [u8; 16],
    sector_size: usize,
    /// Streams shorter than this lie in the mini stream: 4096, or 0 for a file without one.
    mini_cutoff: u64,
    fat: Vec<u32>,
    minifat: Vec<u32>,
    /// Regular sectors backing the root mini stream. A damaged chain only prevents
    /// reads of small streams; regular streams remain accessible. For a damaged chain these are
    /// the sectors before the damage, and `mini_error` says what is wrong.
    mini_sectors: Vec<u32>,
    mini_error: Option<Error>,
    /// The sector chains [`CompoundFile::copy_stream_range`] has followed, so that copying a stream
    /// page by page does not follow its chain from the start for every page. Clones share it.
    chains: Arc<Mutex<Chains>>,
    /// The directory entries. Read-only after open (see [`Entry::children`]): the by-name index
    /// behind [`CompoundFile::child`] is built once when the file is parsed.
    pub entries: Vec<Entry>,
}

// Little-endian reads that cannot panic: a read past the end gives 0. Callers pass slices they
// have already sized (the 512-byte header, a whole sector, a 128-byte directory entry).
pub(crate) fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..).and_then(|s| s.first_chunk::<2>()).map_or(0, |c| u16::from_le_bytes(*c))
}
pub(crate) fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..).and_then(|s| s.first_chunk::<4>()).map_or(0, |c| u32::from_le_bytes(*c))
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    b.get(at..).and_then(|s| s.first_chunk::<8>()).map_or(0, |c| u64::from_le_bytes(*c))
}
fn clsid_at(b: &[u8], at: usize) -> [u8; 16] {
    b.get(at..).and_then(|s| s.first_chunk::<16>()).copied().unwrap_or([0; 16])
}

/// Byte range `[start, end)` of unit `index + skip` of `unit` bytes each, or `None` when the
/// arithmetic overflows `usize` (reachable on 32-bit targets such as wasm32).
pub(crate) fn span(index: usize, skip: usize, unit: usize) -> Option<(usize, usize)> {
    let start = index.checked_add(skip)?.checked_mul(unit)?;
    Some((start, start.checked_add(unit)?))
}

/// The first value of `ids` that came before in it, with its position. More values after it do not change it.
fn repeated(ids: &[u32]) -> Option<(usize, u32)> {
    let mut seen = HashSet::with_capacity(ids.len());
    ids.iter().copied().enumerate().find(|&(_, id)| !seen.insert(id))
}

/// The error of a sector chain that comes back to `sector`.
fn visited_twice(sector: u32) -> Error {
    invalid(format!("sector chain loops: sector {sector} is visited twice"))
}

fn invalid(s: impl Into<String>) -> Error {
    Error::Invalid(s.into())
}

impl<'a> CompoundFile<'a> {
    /// Index the header, FAT, mini FAT, directory and mini stream of `data` with the default
    /// [`Limits`].
    pub fn open(data: &'a [u8]) -> Result<CompoundFile<'a>> {
        Self::open_with(data, Limits::default())
    }

    /// [`CompoundFile::open`] with caller-set limits.
    pub fn open_with(data: &'a [u8], limits: Limits) -> Result<CompoundFile<'a>> {
        Self::parse(Input::Bytes(data), limits)
    }

    /// Open a seekable source without buffering its stream payloads. Sector tables and the
    /// directory are indexed up front. The FAT and mini FAT may occupy up to 64 MiB each.
    /// Mini-stream data is fetched only when requested.
    pub fn open_reader<R: Read + Seek + Send + 'static>(reader: R, limits: Limits) -> Result<Self> {
        Self::parse(Input::reader(reader)?, limits)
    }

    fn parse(data: Input<'a>, limits: Limits) -> Result<Self> {
        if data.len() < 512 {
            return Err(Error::NotCfb);
        }
        let header = data.range(0, 512)?.into_owned();
        if !sniff(&header) || u16_at(&header, 28) != 0xFFFE {
            return Err(Error::NotCfb);
        }
        let version = u16_at(&header, 26);
        let shift = u16_at(&header, 30);
        // §2.2: 9 in version 3 and 12 in version 4, nothing else. The version field itself is not
        // checked: the shift is what decides where every sector lies.
        if shift != 9 && shift != 12 {
            return Err(invalid(format!("sector shift {shift}")));
        }
        let mini_shift = u16_at(&header, 32);
        if 1usize.checked_shl(mini_shift as u32) != Some(MINI_SECTOR_SIZE) {
            return Err(invalid(format!("mini sector shift {mini_shift}")));
        }
        let sector_size = 1usize << shift;
        let n_fat = u32_at(&header, 44) as usize;
        let first_dir = u32_at(&header, 48);
        let first_minifat = u32_at(&header, 60);
        let first_difat = u32_at(&header, 68);
        let mut cf = CompoundFile {
            data,
            limits,
            version,
            header_clsid: clsid_at(&header, 8),
            sector_size,
            mini_cutoff: MINI_STREAM_CUTOFF as u64,
            fat: Vec::new(),
            minifat: Vec::new(),
            mini_sectors: Vec::new(),
            mini_error: None,
            chains: Arc::default(),
            entries: Vec::new(),
        };
        if matches!(cf.data, Input::Reader { .. }) && u32_at(&header, 56) != MINI_STREAM_CUTOFF {
            return Err(invalid("nonstandard mini stream cutoff"));
        }
        cf.load_fat(&header, n_fat, first_difat)?;
        // Directory.
        let dir = cf.read_table(first_dir, limits.max_dir_entries.saturating_mul(128))?;
        let (raw_entries, _) = dir.as_chunks::<128>();
        if raw_entries.len() > limits.max_dir_entries {
            return Err(Error::LimitExceeded(format!("{} directory entries, the limit is {}", raw_entries.len(), limits.max_dir_entries)));
        }
        cf.entries = raw_entries.iter().map(|e| parse_entry(e, version)).collect();
        let (root_start, root_size) = match cf.entries.first() {
            None => return Err(invalid("empty directory")),
            Some(root) if root.kind != EntryKind::Root => return Err(invalid("first directory entry is not the root")),
            Some(root) => (root.start, root.size),
        };
        // §2.2 fixes the cutoff at 4096, so another value in the header's copy is not trusted:
        // it would read a regular-sector stream from the mini stream (or the reverse) and can
        // return wrong bytes without an error. The one exception is a file that states 0 and has
        // neither a mini FAT nor a mini stream: all its streams are in regular sectors.
        if u32_at(&header, 56) == 0 && first_minifat > MAXREGSECT && root_size == 0 {
            cf.mini_cutoff = 0;
        }
        // Mini FAT and mini stream.
        if first_minifat <= MAXREGSECT {
            let mf = cf.read_table(first_minifat, cf.table_limit())?;
            cf.minifat = mf.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        }
        if root_start <= MAXREGSECT && root_size > 0 {
            // A mini stream that is damaged or shorter than the root entry says does not stop the
            // file from opening: only reads that need the missing part fail. Keep whatever prefix
            // of it is still readable (sectors before the damage) so streams that lie in that
            // prefix stay readable.
            let size = root_size.min(cf.data.len() as u64) as usize;
            let chain = cf.chain_ids(root_start, Some(size.div_ceil(sector_size))).and_then(|ids| {
                for (i, &id) in ids.iter().enumerate() {
                    let (start, end) = span(id as usize, 1, sector_size).ok_or_else(|| invalid("mini stream sector overflow"))?;
                    if start >= cf.data.len() || (end > cf.data.len() && i + 1 != ids.len()) {
                        return Err(invalid(format!("sector {id} is outside the file")));
                    }
                }
                Ok(ids)
            });
            match chain {
                Ok(ids) => cf.mini_sectors = ids,
                Err(e) => {
                    cf.mini_sectors = cf.read_mini_stream_prefix(root_start, size);
                    cf.mini_error = Some(e);
                }
            }
        }
        cf.build_tree()?;
        Ok(cf)
    }

    /// An upper bound on the sectors any one chain can hold: the sectors of the file (counting the
    /// header and a cut last sector).
    fn max_sectors(&self) -> usize {
        self.data.len() / self.sector_size + 1
    }

    /// Read the FAT: its sector numbers are the first `n_fat` of the 109 header slots followed by
    /// the DIFAT chain.
    fn load_fat(&mut self, header: &[u8], n_fat: usize, first_difat: u32) -> Result<()> {
        let sector_size = self.sector_size;
        if n_fat.saturating_mul(sector_size) > self.table_limit() {
            return Err(Error::LimitExceeded("FAT exceeds table budget".into()));
        }
        let max_sectors = self.max_sectors();
        if n_fat > max_sectors {
            return Err(invalid(format!("{n_fat} FAT sectors in a {}-byte file", self.data.len())));
        }
        let mut fat_sectors: Vec<u32> = (0..109).map(|i| u32_at(header, 76 + i * 4)).filter(|&s| s <= MAXREGSECT).collect();
        let mut d = first_difat;
        let mut seen = 0;
        while d <= MAXREGSECT && fat_sectors.len() < n_fat {
            seen += 1;
            // a DIFAT chain cannot have more sectors than the file holds; the header's DIFAT sector
            // count (up to 2^32 - 1) is not trusted, or a self-pointing sector loops that often
            if seen > max_sectors {
                return Err(invalid(format!("DIFAT chain loops: more than {max_sectors} sectors in a {}-byte file", self.data.len())));
            }
            let s = self.sector(d)?;
            let per = sector_size / 4 - 1;
            fat_sectors.extend((0..per).map(|i| u32_at(&s, i * 4)).filter(|&v| v <= MAXREGSECT));
            d = u32_at(&s, per * 4);
        }
        // Slots past the header's count are padding (free, or zero from some writers).
        fat_sectors.truncate(n_fat);
        // Every FAT sector is a sector of the file, so none is listed twice. A file that names one
        // sector over and over would otherwise build a FAT many times its own size.
        if let Some((_, dup)) = repeated(&fat_sectors) {
            return Err(invalid(format!("FAT sector {dup} is listed twice")));
        }
        let mut fat = Vec::with_capacity(fat_sectors.len().saturating_mul(sector_size / 4));
        for s in fat_sectors {
            let b = self.sector(s)?;
            fat.extend(b.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)));
        }
        self.fat = fat;
        Ok(())
    }

    /// Sector `n`, whole (FAT and DIFAT sectors: a truncated one is an error).
    fn sector(&self, n: u32) -> Result<Cow<'_, [u8]>> {
        let s = self.sector_tail(n)?;
        if s.len() < self.sector_size {
            return Err(invalid(format!("sector {n} is outside the file")));
        }
        Ok(s)
    }

    /// Sector `n`, or the part of it the file holds when the file ends inside it (some writers do
    /// not pad the last sector). Never empty.
    fn sector_tail(&self, n: u32) -> Result<Cow<'_, [u8]>> {
        let outside = || invalid(format!("sector {n} is outside the file"));
        if n > MAXREGSECT {
            return Err(outside());
        }
        // sector 0 follows the header sector
        let (start, end) = usize::try_from(n).ok().and_then(|i| span(i, 1, self.sector_size)).ok_or_else(|| invalid("sector number overflow"))?;
        if start >= self.data.len() {
            return Err(outside());
        }
        self.data.range(start, end.min(self.data.len()))
    }

    /// The sector numbers of the chain from `start`: all of it, or its first `want` sectors.
    fn chain_ids(&self, start: u32, want: Option<usize>) -> Result<Vec<u32>> {
        match self.follow_chain(start, want) {
            (ids, None) => Ok(ids),
            (_, Some(damage)) => Err(damage),
        }
    }

    /// [`CompoundFile::chain_ids`] that also gives the sectors it visited in a damaged chain. In a
    /// chain that loops, those from the first repeated one on are visited again.
    fn follow_chain(&self, start: u32, want: Option<usize>) -> (Vec<u32>, Option<Error>) {
        // A chain cannot visit more sectors than the file holds. Not `self.fat.len()`: the FAT can
        // be longer than the file has sectors.
        let max_steps = self.max_sectors().min(self.fat.len().saturating_add(1));
        let want = want.unwrap_or(usize::MAX);
        let mut ids = Vec::new();
        let mut damage = None;
        let mut s = start;
        // Any value above `MAXREGSECT` (`ENDOFCHAIN`, `FREESECT`, `FATSECT`, `DIFSECT`, or a
        // reserved index) ends the chain: many writers terminate a chain with `FREESECT` instead
        // of `ENDOFCHAIN`, and the reference reader stops at any such value. A value that big
        // is never a real sector, so it is never pushed into `ids`.
        while s <= MAXREGSECT && ids.len() < want {
            if ids.len() >= max_steps {
                damage = Some(invalid(format!("sector chain loops: more than {max_steps} sectors in a {}-byte file", self.data.len())));
                break;
            }
            #[cfg(test)]
            crate::tests::count_chain_step();
            ids.push(s);
            if ids.len() == want {
                break;
            }
            let Some(&next) = self.fat.get(s as usize) else {
                damage = Some(invalid(format!("sector {s} has no FAT entry")));
                break;
            };
            s = next;
        }
        // A loop shorter than the stream would otherwise read back as repeated data.
        if damage.is_none() {
            damage = repeated(&ids).map(|(_, dup)| visited_twice(dup));
        }
        (ids, damage)
    }

    /// Sectors `from..to` of the chain from `start`, which holds at most `most`. The part of the
    /// chain that was followed is kept and at least doubles when it grows, so the pages of a stream
    /// cost the length of its chain together, in any order.
    fn chain_part(&self, start: u32, from: usize, to: usize, most: usize) -> Result<Vec<u32>> {
        let mut chains = self.chains.lock().unwrap_or_else(PoisonError::into_inner);
        let known = chains.by_start.get(&start);
        if known.is_none_or(|chain| chain.stop.is_none() && chain.ids.len() < to) {
            let want = known.map_or(0, |chain| chain.ids.len().saturating_mul(2)).min(most).max(to);
            let (mut ids, mut damage) = self.follow_chain(start, Some(want));
            if damage.is_some()
                && let Some((at, dup)) = repeated(&ids)
            {
                // The sectors before the damage are sound. How far the chain was followed depends on the parts read
                // before, so the error names the loop also where the chain reached the most steps.
                ids.truncate(at);
                damage = Some(visited_twice(dup));
            }
            let stop = (damage.is_some() || ids.len() < want).then_some(damage);
            chains.keep(start, Chain { ids, stop }, self.max_sectors());
        }
        let chain = chains.by_start.get(&start);
        if let Some(part) = chain.and_then(|chain| chain.ids.get(from..to)) {
            return Ok(part.to_vec());
        }
        Err(chain.and_then(|chain| chain.stop.clone().flatten()).unwrap_or_else(|| invalid("truncated stream chain")))
    }

    /// Concatenate a regular sector chain, up to `limit` bytes. The result is shorter than `limit`
    /// when the chain ends first or the file ends inside the chain's last sector; a sector cut
    /// short anywhere else in the chain is an error.
    fn read_chain(&self, start: u32, limit: Option<usize>) -> Result<Vec<u8>> {
        let ids = self.chain_ids(start, limit.map(|l| l.div_ceil(self.sector_size)))?;
        self.read_sectors(&ids, limit)
    }

    fn read_sectors(&self, ids: &[u32], limit: Option<usize>) -> Result<Vec<u8>> {
        // `limit` is at most the file length (callers check) and the chain holds distinct sectors
        // of the file, so this capacity is bounded by the file's own size.
        let mut out = Vec::with_capacity(limit.unwrap_or(ids.len().saturating_mul(self.sector_size)).min(self.data.len()));
        for (i, &s) in ids.iter().enumerate() {
            let b = self.sector_tail(s)?;
            if b.len() < self.sector_size && i + 1 != ids.len() {
                return Err(invalid(format!("sector {s} is cut short inside a chain (the file may be truncated)")));
            }
            out.extend_from_slice(&b);
        }
        if let Some(l) = limit {
            out.truncate(l);
        }
        Ok(out)
    }

    /// The regular sectors of the root mini stream's chain that are still readable: those before
    /// the first repeated, out-of-range, missing or outside-the-file sector (a sector the file
    /// ends inside is kept, as the last). What a mini stream that is damaged before its end still
    /// holds.
    fn read_mini_stream_prefix(&self, start: u32, size: usize) -> Vec<u32> {
        let want = size.div_ceil(self.sector_size);
        let mut ids = Vec::new();
        let mut visited = std::collections::HashSet::new();
        let mut s = start;
        while ids.len() < want {
            if s > MAXREGSECT || !visited.insert(s) {
                break;
            }
            match span(s as usize, 1, self.sector_size) {
                Some((begin, end)) if begin < self.data.len() => {
                    ids.push(s);
                    if end > self.data.len() {
                        break;
                    }
                }
                _ => break,
            }
            match self.fat.get(s as usize) {
                Some(&n) => s = n,
                None => break,
            }
        }
        ids
    }

    // A seekable input can be arbitrarily large. Bound allocation tables separately from
    // the payload they address; 64 MiB of FAT addresses 64 GiB with 4096-byte sectors.
    fn table_limit(&self) -> usize {
        if matches!(self.data, Input::Reader { .. }) { 64 << 20 } else { usize::MAX }
    }

    fn read_table(&self, start: u32, cap: usize) -> Result<Vec<u8>> {
        let count = cap.div_ceil(self.sector_size);
        let ids = self.chain_ids(start, Some(count.saturating_add(1)))?;
        if ids.len() > count {
            return Err(Error::LimitExceeded("directory or allocation table exceeds limit".into()));
        }
        self.read_sectors(&ids, None)
    }

    /// The error for a read that needs mini stream bytes that are not there: the damage of the
    /// mini stream when it has any, else `what`.
    fn mini_damage(&self, what: &str) -> Error {
        self.mini_error.clone().unwrap_or_else(|| invalid(what))
    }

    fn mini_bytes(&self, id: u32, within: usize, count: usize) -> Result<Cow<'_, [u8]>> {
        let start = (id as usize).checked_mul(MINI_SECTOR_SIZE).and_then(|s| s.checked_add(within)).ok_or_else(|| invalid("mini sector overflow"))?;
        let end = start.checked_add(count).ok_or_else(|| invalid("mini sector overflow"))?;
        let outside = || self.mini_damage("mini sector outside the mini stream");
        let end = end.min(usize::try_from(self.root().size).unwrap_or(usize::MAX));
        if start >= end {
            return Err(outside());
        }
        let sector = self.mini_sectors.get(start / self.sector_size).ok_or_else(outside)?;
        let (base, _) = span(*sector as usize, 1, self.sector_size).ok_or_else(outside)?;
        let offset = base + start % self.sector_size;
        self.data.range(offset, (offset + (end - start)).min(self.data.len()))
    }

    fn read_mini_chain(&self, start: u32, size: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(size.min(crate::MINI_STREAM_CUTOFF as usize));
        self.copy_mini_range(start, 0, size, &mut out)?;
        Ok(out)
    }

    fn copy_mini_range(&self, start: u32, offset: usize, end: usize, mut sink: impl Write) -> Result<()> {
        let want = end.div_ceil(MINI_SECTOR_SIZE);
        let mut ids = Vec::new();
        let mut s = start;
        while ids.len() < want {
            if s > MAXREGSECT {
                return Err(invalid("mini stream chain ends early"));
            }
            ids.push(s);
            s = *self.minifat.get(s as usize).ok_or_else(|| invalid("mini sector has no mini FAT entry"))?;
        }
        if repeated(&ids).is_some() {
            return Err(invalid("mini sector chain loops"));
        }
        for (i, &s) in ids.iter().enumerate().skip(offset / MINI_SECTOR_SIZE) {
            let logical = i * MINI_SECTOR_SIZE;
            let lo = offset.saturating_sub(logical);
            let hi = (end - logical).min(MINI_SECTOR_SIZE);
            let bytes = self.mini_bytes(s, lo, hi - lo)?;
            if bytes.len() != hi - lo {
                // A mini stream kept only up to its damage cuts the stream short: say why.
                return Err(self.mini_damage(if i + 1 != ids.len() { "mini sector is cut short inside a chain" } else { "stream is truncated" }));
            }
            sink.write_all(&bytes).map_err(io_error)?;
        }
        Ok(())
    }

    /// Fill in `children`, `parent` and the by-name index of every storage the root reaches.
    /// Entries nothing reaches (orphans) are left alone, whatever they point at.
    fn build_tree(&mut self) -> Result<()> {
        let n = self.entries.len();
        let mut owner = vec![false; n];
        if let Some(root) = owner.first_mut() {
            *root = true;
        }
        // Storages whose children are still to be walked. Every entry is pushed at most once (it
        // is claimed in `owner` first), so this ends after at most `n` storages.
        let mut pending = vec![0usize];
        while let Some(parent) = pending.pop() {
            let mut kids = Vec::new();
            // in-order walk of the sibling tree, iterative, cycle-safe
            let mut stack: Vec<usize> = Vec::new();
            let mut cur = self.entries.get(parent).map_or(NOSTREAM, |e| e.child);
            loop {
                // A link to an entry that does not exist is treated as no link (the rest of the
                // tree stays readable); a link to an entry already in the tree is a cycle or a
                // shared subtree, which has no sensible reading.
                while let Some(e) = usize::try_from(cur).ok().and_then(|i| self.entries.get(i).map(|e| (i, e.left))) {
                    let (i, left) = e;
                    if owner.get(i).copied().unwrap_or(true) {
                        return Err(invalid(format!("directory entry {i} is referenced twice")));
                    }
                    if let Some(o) = owner.get_mut(i) {
                        *o = true;
                    }
                    stack.push(i);
                    cur = left;
                }
                let Some(top) = stack.pop() else { break };
                kids.push(top);
                cur = self.entries.get(top).map_or(NOSTREAM, |e| e.right);
            }
            for &k in &kids {
                if let Some(e) = self.entries.get_mut(k) {
                    e.parent = Some(parent);
                    if matches!(e.kind, EntryKind::Root | EntryKind::Storage) {
                        pending.push(k);
                    }
                }
            }
            let mut by_name = kids.clone();
            by_name.sort_by(|&a, &b| compare_names(self.name(a), self.name(b)));
            if let Some(p) = self.entries.get_mut(parent) {
                p.children = kids;
                p.by_name = by_name;
            }
        }
        Ok(())
    }

    fn name(&self, id: usize) -> &str {
        self.entries.get(id).map_or("", |e| e.name.as_str())
    }

    /// The root storage entry (id 0).
    pub fn root(&self) -> &Entry {
        // `open` refuses an empty directory, and `entries` is documented read-only after it.
        static EMPTY: Entry = Entry {
            name: String::new(),
            kind: EntryKind::Unknown,
            clsid: [0; 16],
            state_bits: 0,
            created: 0,
            modified: 0,
            start: ENDOFCHAIN,
            size: 0,
            parent: None,
            children: Vec::new(),
            by_name: Vec::new(),
            left: NOSTREAM,
            right: NOSTREAM,
            child: NOSTREAM,
        };
        self.entries.first().unwrap_or(&EMPTY)
    }

    /// Reject a cycle or invalid link anywhere in the root mini-stream sector chain, a root
    /// that starts past the last regular sector, and a chain shorter than the root's size.
    /// Opening remains tolerant so other streams can still be salvaged.
    pub fn validate_root_chain(&self) -> Result<()> {
        let root = self.root();
        if root.size > 0 {
            if root.start > MAXREGSECT {
                return Err(invalid("nonempty root mini stream has no sector chain"));
            }
            let ids = self.chain_ids(root.start, None)?;
            if (ids.len() as u64).saturating_mul(self.sector_size as u64) < root.size {
                return Err(invalid("root mini stream chain is shorter than its size"));
            }
        }
        Ok(())
    }

    pub fn entry(&self, id: usize) -> Option<&Entry> {
        self.entries.get(id)
    }

    /// Child of storage `parent` named `name` (case-insensitive as in §2.6.4). When a damaged
    /// file holds several children of the same name, the first in sibling-tree order wins.
    pub fn child(&self, parent: usize, name: &str) -> Option<usize> {
        let by_name = &self.entries.get(parent)?.by_name;
        let i = by_name.partition_point(|&c| compare_names(self.name(c), name).is_lt());
        by_name.get(i).copied().filter(|&c| compare_names(self.name(c), name).is_eq())
    }

    /// Entry at a `/`-separated path below the root (`""` is the root; empty components, so a
    /// leading `/` too, are ignored).
    pub fn find(&self, path: &str) -> Result<usize> {
        let mut cur = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = self.child(cur, part).ok_or_else(|| Error::NotFound(path.to_string()))?;
        }
        Ok(cur)
    }

    /// Whether `path` names a stream.
    pub fn has_stream(&self, path: &str) -> bool {
        self.find(path).ok().and_then(|id| self.entries.get(id)).is_some_and(|e| e.kind == EntryKind::Stream)
    }

    /// Every storage and stream below the root, parents before their children and siblings in
    /// sibling-tree order. [`CompoundFile::path`] gives the path of each.
    pub fn walk(&self) -> Vec<usize> {
        let mut out = Vec::new();
        // ends: `build_tree` gave every entry at most one parent, so each is pushed at most once
        let mut stack: Vec<usize> = self.root().children.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            out.push(id);
            if let Some(e) = self.entries.get(id) {
                stack.extend(e.children.iter().rev());
            }
        }
        out
    }

    /// The `/`-separated path of entry `id` below the root (`""` for the root itself), or `None`
    /// for an id that does not exist or an entry the root does not reach. Names are joined as
    /// they are: a damaged file may hold a name with a `/` in it, which `find` will not resolve.
    pub fn path(&self, id: usize) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = id;
        // a parent chain is never longer than the directory
        for _ in 0..=self.entries.len() {
            if cur == 0 {
                parts.reverse();
                return Some(parts.join("/"));
            }
            let e = self.entries.get(cur)?;
            parts.push(e.name.as_str());
            cur = e.parent?;
        }
        None
    }

    /// Contents of stream `id`, refused above [`Limits::max_stream_size`].
    pub fn read(&self, id: usize) -> Result<Vec<u8>> {
        self.read_capped(id, u64::MAX)
    }

    /// Contents of stream `id`, refused when it is larger than `cap` bytes (or than
    /// [`Limits::max_stream_size`], whichever is smaller). Nothing is allocated for a refused
    /// stream.
    pub fn read_capped(&self, id: usize, cap: u64) -> Result<Vec<u8>> {
        let e = self.entries.get(id).ok_or_else(|| Error::NotFound(format!("entry {id}")))?;
        if e.kind != EntryKind::Stream {
            return Err(invalid(format!("{:?} is not a stream", e.name)));
        }
        let cap = cap.min(self.limits.max_stream_size);
        if e.size > cap {
            return Err(Error::LimitExceeded(format!("stream {:?} is {} bytes, the limit is {cap}", e.name, e.size)));
        }
        if e.size == 0 {
            return Ok(Vec::new());
        }
        let size = usize::try_from(e.size)
            .ok()
            .filter(|&s| s <= self.data.len())
            .ok_or_else(|| invalid(format!("stream {:?} is larger than the file", e.name)))?;
        if e.size < self.mini_cutoff {
            return self.read_mini_chain(e.start, size);
        }
        let out = self.read_chain(e.start, Some(size))?;
        if out.len() < size {
            return Err(invalid("stream is truncated"));
        }
        Ok(out)
    }

    /// Copy an exact byte range to a sink. Regular streams read only the requested
    /// physical bytes, in chunks of one sector or less. Small streams occupy under 4 KiB. The
    /// followed part of the stream's sector chain is remembered, so a stream can be copied in many
    /// small ranges without following its chain again for each.
    pub fn copy_stream_range(&self, id: usize, offset: u64, length: u64, mut sink: impl Write) -> Result<()> {
        let entry = self.entry(id).ok_or_else(|| Error::NotFound(format!("entry {id}")))?;
        if entry.kind != EntryKind::Stream {
            return Err(invalid("entry is not a stream"));
        }
        let end =
            offset.checked_add(length).filter(|&n| n <= entry.size && n <= self.data.len() as u64).ok_or_else(|| invalid("range outside stream"))?;
        if length == 0 {
            return Ok(());
        }
        if entry.size < self.mini_cutoff {
            return self.copy_mini_range(entry.start, offset as usize, end as usize, sink);
        }
        let start = offset as usize;
        let end = end as usize;
        let first = start / self.sector_size;
        let most = usize::try_from(entry.size.div_ceil(self.sector_size as u64)).unwrap_or(usize::MAX);
        let ids = self.chain_part(entry.start, first, end.div_ceil(self.sector_size), most)?;
        for (i, &sector) in ids.iter().enumerate() {
            let (base, _) = span(sector as usize, 1, self.sector_size).ok_or_else(|| invalid("sector offset overflow"))?;
            let logical = (first + i) * self.sector_size;
            let lo = start.saturating_sub(logical);
            let hi = (end - logical).min(self.sector_size);
            let bytes = self.data.range(base + lo, base + hi)?;
            sink.write_all(&bytes).map_err(io_error)?;
        }
        Ok(())
    }

    /// How many sector numbers the remembered chains have room for together.
    #[cfg(test)]
    pub(crate) fn remembered_sectors(&self) -> usize {
        let chains = self.chains.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(chains.held, chains.by_start.values().map(|chain| chain.ids.len()).sum::<usize>());
        chains.by_start.values().map(|chain| chain.ids.capacity()).sum()
    }

    /// Contents of the stream at `path`.
    pub fn read_path(&self, path: &str) -> Result<Vec<u8>> {
        self.read(self.find(path)?)
    }

    /// Contents of the stream at `path`, refused when larger than `cap` bytes.
    pub fn read_path_capped(&self, path: &str, cap: u64) -> Result<Vec<u8>> {
        self.read_capped(self.find(path)?, cap)
    }

    /// Sector size in bytes (512 or 4096).
    pub fn sector_size(&self) -> usize {
        self.sector_size
    }
}

/// The name of a 128-byte directory entry: the UTF-16 code units its length field covers, up to
/// the first NUL.
pub(crate) fn entry_name(b: &[u8; 128]) -> String {
    let name_len = (u16_at(b, 64) as usize).min(64);
    let units: Vec<u16> = (0..name_len / 2).map(|i| u16_at(b, i * 2)).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

fn parse_entry(b: &[u8; 128], version: u16) -> Entry {
    let kind = match b.get(66) {
        Some(5) => EntryKind::Root,
        Some(1) => EntryKind::Storage,
        Some(2) => EntryKind::Stream,
        _ => EntryKind::Unknown,
    };
    let size = u64_at(b, 120);
    Entry {
        name: entry_name(b),
        kind,
        clsid: clsid_at(b, 80),
        state_bits: u32_at(b, 96),
        created: u64_at(b, 100),
        modified: u64_at(b, 108),
        start: u32_at(b, 116),
        // only version 4 has 64-bit sizes; earlier files may leave garbage in the high half (§2.6.3)
        size: if version >= 4 { size } else { size & 0xFFFF_FFFF },
        parent: None,
        children: Vec::new(),
        by_name: Vec::new(),
        left: u32_at(b, 68),
        right: u32_at(b, 72),
        child: u32_at(b, 76),
    }
}

#[cfg(test)]
mod tests {
    use crate::{CompoundFile, Version, write_streams};

    /// §2.2 fixes Mini Stream Cutoff Size at 0x00001000; the header's copy does not decide where a
    /// stream lies. A file that writes another value there is still laid out by 4096: both a mini
    /// stream and a regular-sector stream of the boundary sizes must read back as written.
    #[test]
    fn the_mini_stream_cutoff_is_fixed_at_4096_not_the_header_field() {
        let small = [7u8; 4095];
        let large = [9u8; 4096];
        let file = write_streams(Version::V3, &[("m", &small), ("x", &large)]).unwrap();
        for cutoff in [0u32, 1, 512, 4096, 8192, u32::MAX] {
            let mut data = file.clone();
            data[56..60].copy_from_slice(&cutoff.to_le_bytes());
            let cf = CompoundFile::open(&data).unwrap();
            assert_eq!(cf.read_path("m").unwrap().as_slice(), &small[..], "cutoff {cutoff}");
            assert_eq!(cf.read_path("x").unwrap().as_slice(), &large[..], "cutoff {cutoff}");
        }
    }

    /// A file that states a cutoff of 0 and has no mini stream keeps its short streams in regular
    /// sectors.
    #[test]
    fn a_zero_cutoff_without_a_mini_stream_reads_regular_sectors() {
        let data: Vec<u8> = (0..4096u32).map(|i| i as u8).collect();
        let mut file = write_streams(Version::V3, &[("x", &data)]).unwrap();
        let name: Vec<u8> = [b'x', 0].into_iter().chain([0u8; 62]).chain([4, 0, 2]).collect();
        let at = file.windows(name.len()).position(|w| w == name.as_slice()).unwrap();
        file[at + 120..at + 128].copy_from_slice(&100u64.to_le_bytes());
        file[56..60].copy_from_slice(&0u32.to_le_bytes());
        let cf = CompoundFile::open(&file).unwrap();
        assert_eq!(cf.read_path("x").unwrap().as_slice(), &data[..100]);
        // With the field left at 4096 the stream is placed in the mini stream, which is absent.
        file[56..60].copy_from_slice(&4096u32.to_le_bytes());
        assert!(CompoundFile::open(&file).unwrap().read_path("x").is_err());
    }

    /// A damaged mini stream is an error even when the cutoff field is 0: the stream's start is a
    /// mini sector number, and reading it as a sector number returns another stream's bytes.
    #[test]
    fn a_zero_cutoff_does_not_turn_a_damaged_mini_stream_into_other_bytes() {
        let mut file = write_streams(Version::V3, &[("m", &[7u8; 100]), ("x", &[9u8; 4096])]).unwrap();
        file[56..60].copy_from_slice(&0u32.to_le_bytes());
        // The root entry is the first of the directory; zero its size, so the mini stream is gone.
        let dir = u32::from_le_bytes(file[48..52].try_into().unwrap()) as usize;
        let root = (dir + 1) * 512;
        file[root + 120..root + 128].fill(0);
        assert!(CompoundFile::open(&file).unwrap().read_path("m").is_err());
    }
}
