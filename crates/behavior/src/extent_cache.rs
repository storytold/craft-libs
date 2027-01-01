//! `ExtentCache`: extents of rows kept by what the row shows and how it was laid out, so a list that opens again needs to
//! measure nothing.
//!
//! # Saved form, version 2
//!
//! [`MemoryExtentCache::to_bytes`] and [`from_bytes`](MemoryExtentCache::from_bytes) turn a cache into bytes and back;
//! reading and writing a file is the caller's. All numbers are little-endian.
//!
//! | Size | Field |
//! |---|---|
//! | 8 | Magic `CRFTEXTC` |
//! | 2 | Version, 2 |
//! | 4 | Number of keys |
//! | … | The keys, the one used last first |
//! | 16 | Checksum of all bytes before it: 128-bit FNV-1a. It catches damage, not forgery |
//!
//! Each key is its `width_px` (4 bytes), `scale_bits` (4), `measure` (8), `mode` (8), `language` (8), `version` (4), the
//! number of its rows (4), and its rows, the one used last first. A row is its content hash (16), its extent (4, `f32`, from
//! 0 to 2^40), the faces it rests on (1: 0 for none, 1 for faces of a shelf, 2 for all that can bring a face), how many of
//! the shelf's (4), what stands for the shelf (8, [`FacesNow::shelf`]) and for all else (8, [`FacesNow::open`]); each is 0
//! where the row does not rest on it. Rows that rest on what only this run of the app has are not saved.
//!
//! A saved cache can be lost at any time: at any error start with an empty one.

use crate::extent_index::MAX_EXTENT;
use crate::row_plan::{ContentHash, FacesNow, KeyedExtent, MeasureId, Reliance};
use crate::stable_hash::StableHash;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const MAGIC: [u8; 8] = *b"CRFTEXTC";
const VERSION: u16 = 2;
const CHECKSUM: usize = 16;
/// The bytes of a key without its rows.
const KEY_BYTES: usize = 40;
const ROW_BYTES: usize = 41;
/// The rows that a [`SharedExtentCache`] reads before it lets others go on.
const COPIED_AT_ONCE: usize = 1024;

/// How a row was laid out: all that changes its extent besides its content. If any of it but [`faces`](Self::faces) changes,
/// every extent does, so a cache drops extents by the key and not one by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ExtentKey {
    /// The width of the row in whole pixels of the screen. Rows are laid out at [`width`](Self::width), which is this width
    /// in points, or two widths that share a key could break a line at different words.
    pub width_px: u32,
    /// The pixels to a point, as the bits of an `f32`.
    pub scale_bits: u32,
    /// All that the texts are measured with, the language and the direction of the interface included
    /// ([`MeasureId::from_parts`]).
    pub measure: MeasureId,
    /// The caller's number for one of several ways to lay a row out: a compact view.
    pub mode: u64,
    /// The language of the interface, as the [`stable_id`] of its tag. It changes how texts are laid out (how capitals are
    /// written, where lines break), and the texts that the app itself puts into rows. A measure made from its parts has it
    /// too; it is a field of its own for a measure that has not.
    pub language: u64,
    /// The version of the caller's code that makes plans from its data. Raise it where a row of the same content hash is to
    /// be painted at another height.
    pub version: u32,
    /// The faces at hand that `measure` does not name ([`TextMeasure::faces`](crate::TextMeasure::faces)). They change the
    /// extents of the rows that rest on them only.
    pub faces: FacesNow,
}

impl ExtentKey {
    /// The key of rows in a room of `width` points on a screen of `pixels_per_point`, with 0 for the numbers of the caller.
    ///
    /// The width is cut to whole pixels, so a row never reaches past the room. A width less than 1/16 of a pixel below a
    /// whole one counts as that, as the difference is of rounding. A width that is negative or not a number counts as 0, and
    /// a scale that is not above 0 as 1.
    pub fn new(width: f32, pixels_per_point: f32, measure: MeasureId) -> Self {
        let scale = if pixels_per_point > 0.0 && pixels_per_point.is_finite() { pixels_per_point } else { 1.0 };
        // A cast to a whole number holds it within its range and takes what is not a number for 0.
        let width_px = (f64::from(width) * f64::from(scale) + 1.0 / 16.0).floor() as u32;
        ExtentKey { width_px, scale_bits: scale.to_bits(), measure, mode: 0, language: 0, version: 0, faces: FacesNow::default() }
    }

    /// The key with the faces the measure has at hand ([`TextMeasure::faces`](crate::TextMeasure::faces)).
    #[must_use]
    pub const fn faces(mut self, faces: FacesNow) -> Self {
        self.faces = faces;
        self
    }

    /// The key of the same rows in a room of `width` points.
    #[must_use]
    pub fn at_width(self, width: f32) -> Self {
        ExtentKey { width_px: ExtentKey::new(width, f32::from_bits(self.scale_bits), self.measure).width_px, ..self }
    }

    /// The width in points that rows are laid out and painted in.
    pub fn width(&self) -> f32 {
        let scale = f64::from(f32::from_bits(self.scale_bits));
        let width = f64::from(self.width_px) / scale;
        if width.is_finite() && width > 0.0 { width as f32 } else { 0.0 }
    }
}

/// A number that stands for `parts`, the same in every run and on every platform: for a field of an [`ExtentKey`] made from
/// names and versions.
pub fn stable_id<P: AsRef<[u8]>>(parts: impl IntoIterator<Item = P>) -> u64 {
    let mut hash = StableHash::new();
    for part in parts {
        hash.part(part.as_ref());
    }
    hash.short()
}

/// The extent a row was measured at, and how far it rests on the faces the measure had at hand
/// ([`ExtentKey::faces`]). A plain number is an extent that no face changes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MeasuredExtent {
    /// The extent, in points.
    pub extent: f32,
    /// How far it rests on the faces.
    pub reliance: Reliance,
}

impl MeasuredExtent {
    /// A row of the extent `extent` that rests on the faces as `reliance` says.
    pub const fn new(extent: f32, reliance: Reliance) -> Self {
        MeasuredExtent { extent, reliance }
    }
}

impl From<f32> for MeasuredExtent {
    fn from(extent: f32) -> Self {
        MeasuredExtent::new(extent, Reliance::Fixed)
    }
}

impl From<&KeyedExtent> for MeasuredExtent {
    fn from(extent: &KeyedExtent) -> Self {
        MeasuredExtent::new(extent.extent(), extent.reliance())
    }
}

/// Where extents are kept between uses of a row. An extent of one content under one key stays right for ever, so a cache may
/// forget but never has to be told of a change.
pub trait ExtentCache {
    /// The extent kept for `content` laid out by `key`, or by the same key with other [`faces`](ExtentKey::faces) where that
    /// changes nothing for the row ([`KeyedExtent::is_for`]).
    fn get(&mut self, content: ContentHash, key: &ExtentKey) -> Option<f32>;

    /// Keeps an extent, which only [`RowPlan::extent_for`](crate::RowPlan::extent_for) makes. Leave out rows that are still
    /// changing: each of their states is content of its own.
    fn put(&mut self, extent: &KeyedExtent);
}

/// An [`ExtentCache`] in memory, bounded. For each of `keys` keys it keeps exactly the `rows` rows used last, where
/// [`get`](ExtentCache::get) and [`put`](ExtentCache::put) are use. Only a `put` of a row or a key that is not there drops
/// one. Of the rows that is the one used longest ago. Of the keys it is the one used longest ago among those with less than
/// half as many rows as the fullest, if there are such: the widths that a resize passes through have only the rows that were
/// in view, and the width before it stays. Of a row that was measured with other faces the last extent is kept.
#[derive(Clone, Debug)]
pub struct MemoryExtentCache {
    /// The key used last at the end.
    tables: Vec<Table>,
    rows: usize,
    keys: usize,
}

/// The extents under one key.
#[derive(Clone, Debug)]
struct Table {
    /// Without its faces.
    key: ExtentKey,
    extents: HashMap<ContentHash, Row>,
    /// The rows by the turn they were used in, the one used longest ago first.
    turns: BTreeMap<u64, ContentHash>,
}

/// An extent, with the faces it was measured with and how far it rests on them.
#[derive(Clone, Copy, Debug)]
struct Row {
    extent: f32,
    reliance: Reliance,
    faces: FacesNow,
    /// The turn it was used in.
    turn: u64,
}

impl Row {
    /// What the saved form names the faces with; `None` where the row is not to be saved.
    fn saved_faces(&self) -> Option<SavedFaces> {
        let FacesNow { shelf, loaded, shelf_lasts, open, lasting, .. } = self.faces;
        match self.reliance {
            Reliance::Fixed => Some((0, 0, 0, 0)),
            Reliance::Loaded if shelf_lasts => Some((1, loaded, shelf, 0)),
            Reliance::Open if lasting && (shelf_lasts || (shelf, loaded) == (0, 0)) => Some((2, loaded, shelf, open)),
            _ => None,
        }
    }

    /// The reliance and the faces that [`saved_faces`](Self::saved_faces) named.
    fn read_faces(saved: SavedFaces) -> Option<(Reliance, FacesNow)> {
        let on_shelf = |shelf, loaded, open| FacesNow::new(shelf, loaded, open).from_lasting_shelf(loaded);
        match saved {
            (0, 0, 0, 0) => Some((Reliance::Fixed, FacesNow::default())),
            (1, loaded, shelf, 0) => Some((Reliance::Loaded, on_shelf(shelf, loaded, 0))),
            (2, 0, 0, open) => Some((Reliance::Open, FacesNow::lasting(open))),
            (2, loaded, shelf, open) => Some((Reliance::Open, on_shelf(shelf, loaded, open).from_lasting_providers())),
            _ => None,
        }
    }
}

/// What a row rests on, how many faces of the shelf, the shelf and what stands for all else, as saved.
type SavedFaces = (u8, u32, u64, u64);

impl Table {
    fn new(key: ExtentKey) -> Self {
        Table { key: key.faces(FacesNow::default()), extents: HashMap::new(), turns: BTreeMap::new() }
    }

    fn next_turn(&self) -> u64 {
        self.turns.last_key_value().map_or(0, |(turn, _)| turn + 1)
    }

    fn get(&mut self, content: ContentHash, faces: &FacesNow) -> Option<MeasuredExtent> {
        let next = self.next_turn();
        let row = self.extents.get_mut(&content).filter(|row| row.faces.keep(row.reliance, faces))?;
        self.turns.remove(&row.turn);
        row.turn = next;
        self.turns.insert(next, content);
        Some(MeasuredExtent::new(row.extent, row.reliance))
    }

    fn put(&mut self, content: ContentHash, row: Row, most: usize) {
        let next = self.next_turn();
        if let Some(before) = self.extents.insert(content, Row { turn: next, ..row }) {
            self.turns.remove(&before.turn);
        }
        self.turns.insert(next, content);
        if self.extents.len() > most
            && let Some((_, oldest)) = self.turns.pop_first()
        {
            self.extents.remove(&oldest);
        }
    }
}

impl MemoryExtentCache {
    /// An empty cache for `keys` keys of `rows` rows each, both at least 1. A row takes about 130 bytes.
    pub fn new(rows: usize, keys: usize) -> Self {
        MemoryExtentCache { tables: Vec::new(), rows: rows.max(1), keys: keys.max(1) }
    }

    /// The number of extents kept.
    pub fn len(&self) -> usize {
        self.tables.iter().map(|table| table.extents.len()).sum()
    }

    /// Whether nothing is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Keeps the extent of a row that was not measured from a [`RowPlan`](crate::RowPlan), as `put` keeps one that was. The
    /// caller vouches that `extent` is what `content` takes when it is laid out by `key`. One that no row can have (below
    /// 0, above 2^40 or not a number) is not kept.
    pub fn remember(&mut self, content: ContentHash, key: &ExtentKey, extent: impl Into<MeasuredExtent>) {
        let MeasuredExtent { extent, reliance } = extent.into();
        if !(0.0..=MAX_EXTENT).contains(&extent) {
            return;
        }
        let rows = self.rows;
        let row = Row { extent, reliance, faces: key.faces, turn: 0 };
        if let Some(table) = self.table(key) {
            table.put(content, row, rows);
            return;
        }
        if self.tables.len() >= self.keys {
            let fullest = self.tables.iter().map(|table| table.extents.len()).max().unwrap_or(0);
            let passing = self.tables.iter().position(|table| table.extents.len() * 2 < fullest);
            self.tables.remove(passing.unwrap_or(0));
        }
        let mut table = Table::new(*key);
        table.put(content, row, rows);
        self.tables.push(table);
    }

    /// Adds the extents of `later`, which were used after those here.
    fn merge(&mut self, later: MemoryExtentCache) {
        for table in &later.tables {
            self.merge_table(table, 0);
        }
        self.bound();
    }

    /// Adds the extents of `later` that were used in the turn `from` or after it. The key is then the one used last.
    fn merge_table(&mut self, later: &Table, from: u64) {
        let at = self.tables.iter().position(|table| table.key == later.key);
        let mut into = at.map_or_else(|| Table::new(later.key), |at| self.tables.remove(at));
        for content in later.turns.range(from..).map(|(_, content)| content) {
            if let Some(row) = later.extents.get(content) {
                into.put(*content, *row, self.rows);
            }
        }
        self.tables.push(into);
    }

    /// Drops what is more than the bounds allow, the keys and the rows used longest ago.
    fn bound(&mut self) {
        self.tables.drain(..self.tables.len().saturating_sub(self.keys));
        for table in &mut self.tables {
            while table.extents.len() > self.rows
                && let Some((_, oldest)) = table.turns.pop_first()
            {
                table.extents.remove(&oldest);
            }
        }
    }

    /// What `get` finds, with how far it rests on the faces of `key`.
    pub(crate) fn find(&mut self, content: ContentHash, key: &ExtentKey) -> Option<MeasuredExtent> {
        self.table(key)?.get(content, &key.faces)
    }

    /// The table of `key`, which is now the one used last.
    fn table(&mut self, key: &ExtentKey) -> Option<&mut Table> {
        let key = key.faces(FacesNow::default());
        let at = self.tables.iter().rposition(|table| table.key == key)?;
        if let Some(later) = self.tables.get_mut(at..) {
            later.rotate_left(1);
        }
        self.tables.last_mut()
    }

    /// The saved form, described [above](self). It holds the order of use, so a cache that is loaded forgets in the order
    /// this one would. Rows that rest on what only this run of the app has ([`FacesNow`]) are left out.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(14 + CHECKSUM + self.tables.len() * KEY_BYTES + self.len() * ROW_BYTES);
        bytes.extend(MAGIC);
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend((self.tables.len() as u32).to_le_bytes());
        for Table { key, extents, turns } in self.tables.iter().rev() {
            let ExtentKey { width_px, scale_bits, measure, mode, language, version, faces: _ } = key;
            bytes.extend(width_px.to_le_bytes());
            bytes.extend(scale_bits.to_le_bytes());
            bytes.extend(measure.0.to_le_bytes());
            bytes.extend(mode.to_le_bytes());
            bytes.extend(language.to_le_bytes());
            bytes.extend(version.to_le_bytes());
            let saved = |content: &ContentHash| extents.get(content).and_then(|row| Some((*content, row.extent, row.saved_faces()?)));
            let rows: Vec<(ContentHash, f32, SavedFaces)> = turns.values().rev().filter_map(saved).collect();
            bytes.extend((rows.len() as u32).to_le_bytes());
            for (content, extent, (rests_on, loaded, shelf, open)) in rows {
                bytes.extend(content.0.to_le_bytes());
                bytes.extend(extent.to_le_bytes());
                bytes.push(rests_on);
                bytes.extend(loaded.to_le_bytes());
                bytes.extend(shelf.to_le_bytes());
                bytes.extend(open.to_le_bytes());
            }
        }
        let sum = checksum(&bytes);
        bytes.extend(sum);
        bytes
    }

    /// The cache saved as `bytes`, with the bounds of [`new`](Self::new): of a larger one the keys and the rows used last are
    /// taken. Any bytes are safe to give. What is allocated is bounded by the length of `bytes` and by `rows` and `keys`,
    /// whatever counts the bytes state.
    pub fn from_bytes(bytes: &[u8], rows: usize, keys: usize) -> Result<Self, ExtentCacheError> {
        let mut read = Bytes(bytes);
        if read.take::<8>() != Ok(MAGIC) {
            return Err(ExtentCacheError::NotExtentCache);
        }
        let version = u16::from_le_bytes(read.take()?);
        if version != VERSION {
            return Err(ExtentCacheError::UnsupportedVersion(version));
        }
        let (body, sum) = bytes.split_last_chunk::<CHECKSUM>().ok_or(ExtentCacheError::Damaged)?;
        if checksum(body) != *sum {
            return Err(ExtentCacheError::Damaged);
        }
        let mut read = Bytes(body.get(10..).ok_or(ExtentCacheError::Damaged)?);
        let mut cache = Self::new(rows, keys);
        for _ in 0..read.count()? {
            let table = Self::read_table(&mut read, cache.rows)?;
            if cache.tables.iter().any(|other| other.key == table.key) {
                return Err(ExtentCacheError::Damaged);
            }
            if cache.tables.len() < cache.keys {
                cache.tables.push(table);
            }
        }
        cache.tables.reverse();
        if read.0.is_empty() { Ok(cache) } else { Err(ExtentCacheError::Damaged) }
    }

    fn read_table(read: &mut Bytes<'_>, most: usize) -> Result<Table, ExtentCacheError> {
        let mut table = Table::new(ExtentKey {
            width_px: u32::from_le_bytes(read.take()?),
            scale_bits: u32::from_le_bytes(read.take()?),
            measure: MeasureId(u64::from_le_bytes(read.take()?)),
            mode: u64::from_le_bytes(read.take()?),
            language: u64::from_le_bytes(read.take()?),
            version: u32::from_le_bytes(read.take()?),
            faces: FacesNow::default(),
        });
        let count = read.count()?;
        for at in 0..count {
            let content = ContentHash(u128::from_le_bytes(read.take()?));
            let extent = f32::from_le_bytes(read.take()?);
            let [rests_on] = read.take()?;
            let faces = (rests_on, u32::from_le_bytes(read.take()?), u64::from_le_bytes(read.take()?), u64::from_le_bytes(read.take()?));
            let (reliance, faces) = Row::read_faces(faces).ok_or(ExtentCacheError::Damaged)?;
            if !(0.0..=MAX_EXTENT).contains(&extent) || table.extents.contains_key(&content) {
                return Err(ExtentCacheError::Damaged);
            }
            if at < most {
                // The first was used last.
                let turn = (count - at) as u64;
                table.extents.insert(content, Row { extent, reliance, faces, turn });
                table.turns.insert(turn, content);
            }
        }
        Ok(table)
    }
}

impl ExtentCache for MemoryExtentCache {
    fn get(&mut self, content: ContentHash, key: &ExtentKey) -> Option<f32> {
        self.find(content, key).map(|found| found.extent)
    }

    fn put(&mut self, extent: &KeyedExtent) {
        self.remember(extent.content(), extent.key(), extent);
    }
}

/// A [`MemoryExtentCache`] that several lists use together, and that a thread can load and save while they do. A clone is the
/// same cache.
#[derive(Clone, Debug)]
pub struct SharedExtentCache(Arc<Mutex<Counted>>);

#[derive(Debug)]
struct Counted {
    cache: MemoryExtentCache,
    /// How many extents were kept that a saved cache can hold.
    kept: u64,
}

impl SharedExtentCache {
    /// Shares `cache`.
    pub fn new(cache: MemoryExtentCache) -> Self {
        SharedExtentCache(Arc::new(Mutex::new(Counted { cache, kept: 0 })))
    }

    /// As [`MemoryExtentCache::remember`].
    pub fn remember(&self, content: ContentHash, key: &ExtentKey, extent: impl Into<MeasuredExtent>) {
        let extent = extent.into();
        let mut own = self.lock();
        own.kept += u64::from(Row { extent: extent.extent, reliance: extent.reliance, faces: key.faces, turn: 0 }.saved_faces().is_some());
        own.cache.remember(content, key, extent);
    }

    /// Adds what `saved` has and this cache has not: a cache that was loaded after the list opened. Others go on using this
    /// one meanwhile: none of them waits for more than a few rows.
    pub fn take_in(&self, mut saved: MemoryExtentCache) {
        let (own, seen) = self.copy();
        {
            let bounds = self.lock();
            (saved.rows, saved.keys) = (bounds.cache.rows, bounds.cache.keys);
        }
        saved.merge(own);
        let old = {
            let mut own = self.lock();
            // What was used since it was copied, which is little.
            for table in &own.cache.tables {
                let from = seen.iter().find(|(key, _)| *key == table.key).map_or(0, |(_, next)| *next);
                saved.merge_table(table, from);
            }
            saved.bound();
            std::mem::replace(&mut own.cache, saved)
        };
        drop(old);
    }

    /// The rows, read a few at a time so that nobody waits, with the turn of each table up to which they are read.
    fn copy(&self) -> (MemoryExtentCache, Vec<(ExtentKey, u64)>) {
        let (mut copy, keys) = {
            let own = self.lock();
            let keys: Vec<ExtentKey> = own.cache.tables.iter().map(|table| table.key).collect();
            (MemoryExtentCache::new(own.cache.rows, own.cache.keys), keys)
        };
        let mut seen = Vec::with_capacity(keys.len());
        for key in keys {
            let mut table = Table::new(key);
            let mut next = 0;
            loop {
                let rows: Vec<(ContentHash, Row)> = {
                    let own = self.lock();
                    // A table that was dropped meanwhile has no more rows.
                    let Some(from) = own.cache.tables.iter().find(|table| table.key == key) else { break };
                    // Rows that are used meanwhile get a later turn and are read again there.
                    let turns = from.turns.range(next..).take(COPIED_AT_ONCE);
                    turns.filter_map(|(_, content)| Some((*content, *from.extents.get(content)?))).collect()
                };
                let Some((_, last)) = rows.last() else { break };
                next = last.turn + 1;
                for (content, row) in rows {
                    table.put(content, row, usize::MAX);
                }
            }
            seen.push((key, next));
            copy.tables.push(table);
        }
        (copy, seen)
    }

    /// How many extents were kept that [`to_bytes`](Self::to_bytes) can save: with another number than when it was saved
    /// last there may be something to save.
    pub fn kept(&self) -> u64 {
        self.lock().kept
    }

    /// The saved form ([`MemoryExtentCache::to_bytes`]). Others go on using the cache meanwhile: none of them waits for more
    /// than a few rows.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.copy().0.to_bytes()
    }

    pub(crate) fn find(&self, content: ContentHash, key: &ExtentKey) -> Option<MeasuredExtent> {
        self.lock().cache.find(content, key)
    }

    fn lock(&self) -> MutexGuard<'_, Counted> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Why bytes are no saved cache. Start with an empty one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExtentCacheError {
    /// The bytes are something else.
    NotExtentCache,
    /// The bytes are of a version of the form that this one does not read.
    UnsupportedVersion(u16),
    /// The bytes are cut short or changed.
    Damaged,
}

impl fmt::Display for ExtentCacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtentCacheError::NotExtentCache => f.write_str("not a saved extent cache"),
            ExtentCacheError::UnsupportedVersion(version) => write!(f, "extent cache version {version} is not supported"),
            ExtentCacheError::Damaged => f.write_str("the saved extent cache is damaged"),
        }
    }
}

impl std::error::Error for ExtentCacheError {}

fn checksum(bytes: &[u8]) -> [u8; CHECKSUM] {
    let mut hash = StableHash::new();
    hash.bytes(bytes);
    hash.finish().to_le_bytes()
}

/// The bytes not read yet.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], ExtentCacheError> {
        let (taken, rest) = self.0.split_first_chunk::<N>().ok_or(ExtentCacheError::Damaged)?;
        self.0 = rest;
        Ok(*taken)
    }

    fn count(&mut self) -> Result<usize, ExtentCacheError> {
        self.take().map(|count| u32::from_le_bytes(count) as usize)
    }
}
