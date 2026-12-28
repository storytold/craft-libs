//! The bytes of a file being read: a buffer in memory, or a source that hands over the ranges it is
//! asked for ([`ReadAt`]).

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::io;
use std::ops::Range;

/// The bytes [`Cached`] reads at a time.
const BLOCK: usize = 16 << 10;
/// The entries of each table of a [`BlockTable`].
const TABLE_SIZE: usize = 16;

/// A file that is read in ranges, such as one that stays on disk.
///
/// The bytes must stay the same during a read: the reader takes offsets from one range and follows
/// them into another.
pub trait ReadAt {
    /// The size of the file in bytes.
    fn len(&self) -> u64;

    /// Whether the file has no bytes.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fills `out` with the bytes at `offset`. The reader asks only for ranges inside
    /// [`ReadAt::len`], and asks for nothing more after an error.
    fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()>;
}

/// A [`ReadAt`] with its size, and the error that ended its reads.
pub(crate) struct File<'a> {
    source: &'a dyn ReadAt,
    len: usize,
    failed: RefCell<Option<io::Error>>,
}

impl<'a> File<'a> {
    /// `source`, `len` bytes long.
    pub(crate) fn new(source: &'a dyn ReadAt, len: usize) -> Self {
        File { source, len, failed: RefCell::new(None) }
    }

    /// The error that ended the reads. What was read after it lacks bytes that the file may hold.
    pub(crate) fn into_error(self) -> Option<io::Error> {
        self.failed.into_inner()
    }

    /// Fills `out` with the bytes at `at`, or `None` when they can't be read now or a read failed
    /// before.
    fn fill(&self, at: usize, out: &mut [u8]) -> Option<()> {
        if self.failed.borrow().is_some() {
            return None;
        }
        self.source.read_at(at as u64, out).map_err(|e| self.failed.replace(Some(e))).ok()
    }

    /// An empty list with room for `len` items, or `None` if the file has an error or the
    /// allocation fails. An allocation failure becomes the file's error.
    fn reserve<T>(&self, len: usize) -> Option<Vec<T>> {
        if self.failed.borrow().is_some() {
            return None;
        }
        let mut out = Vec::new();
        if out.try_reserve_exact(len).is_err() {
            self.failed.replace(Some(io::ErrorKind::OutOfMemory.into()));
            return None;
        }
        Some(out)
    }

    /// The bytes of `at`, a range inside the file.
    fn read(&self, at: Range<usize>) -> Option<Vec<u8>> {
        let mut out = self.reserve(at.len())?;
        out.resize(at.len(), 0);
        self.fill(at.start, &mut out)?;
        Some(out)
    }
}

/// The bytes of a file. Nothing read through this is kept.
#[derive(Clone, Copy)]
pub(crate) enum Bytes<'a> {
    Memory(&'a [u8]),
    File(&'a File<'a>),
}

impl<'a> From<&'a [u8]> for Bytes<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        Bytes::Memory(bytes)
    }
}

impl<'a> From<&'a Vec<u8>> for Bytes<'a> {
    fn from(bytes: &'a Vec<u8>) -> Self {
        Bytes::Memory(bytes)
    }
}

impl<'a, const N: usize> From<&'a [u8; N]> for Bytes<'a> {
    fn from(bytes: &'a [u8; N]) -> Self {
        Bytes::Memory(bytes)
    }
}

impl std::fmt::Debug for Bytes<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.len())
    }
}

impl<'a> Bytes<'a> {
    pub(crate) fn len(self) -> usize {
        match self {
            Bytes::Memory(bytes) => bytes.len(),
            Bytes::File(file) => file.len,
        }
    }

    /// The bytes of `at`, or `None` when the file ends before them or they can't be read.
    pub(crate) fn read(self, at: Range<usize>) -> Option<Cow<'a, [u8]>> {
        match self {
            Bytes::Memory(bytes) => bytes.get(at).map(Cow::Borrowed),
            Bytes::File(file) if at.start <= at.end && at.end <= file.len => file.read(at).map(Cow::Owned),
            Bytes::File(_) => None,
        }
    }

    /// The first `most` bytes, or all of a shorter file. Empty when they can't be read.
    pub(crate) fn head(self, most: usize) -> Cow<'a, [u8]> {
        self.read(0..most.min(self.len())).unwrap_or_default()
    }

    /// The bytes of `at` one after the other, or `None` when the file ends before them.
    pub(crate) fn part(self, at: Range<usize>) -> Option<Part<'a>> {
        (at.start <= at.end && at.end <= self.len()).then_some(Part { bytes: self, at })
    }
}

/// A range of a file, read in order.
pub(crate) struct Part<'a> {
    bytes: Bytes<'a>,
    at: Range<usize>,
}

impl io::Read for Part<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = out.len().min(self.at.len());
        let Some(out) = out.get_mut(..n).filter(|out| !out.is_empty()) else { return Ok(0) };
        let start = self.at.start;
        match self.bytes {
            Bytes::Memory(bytes) => out.copy_from_slice(bytes.get(start..start + n).ok_or(io::ErrorKind::UnexpectedEof)?),
            // The file keeps the error itself.
            Bytes::File(file) => file.fill(start, out).ok_or(io::ErrorKind::Other)?,
        }
        self.at.start += n;
        Ok(n)
    }
}

/// The bytes of a file whose ranges are lent out. Those of a [`ReadAt`] are read in blocks on first
/// use and kept, at most about three times the file's size in all.
pub(crate) struct Cached<'a> {
    bytes: Bytes<'a>,
    blocks: OnceCell<Option<BlockTable>>,
    /// The bytes of the ranges kept in [`Block::across`].
    across: std::cell::Cell<usize>,
    /// The whole file, read when the ranges asked for overlap too much to keep each of them.
    whole: OnceCell<Option<Vec<u8>>>,
}

/// [`BLOCK`] bytes of a file, fewer at its end.
#[derive(Default)]
struct Block {
    /// `None` when they can't be read.
    bytes: OnceCell<Option<Vec<u8>>>,
    /// The first range asked for that starts in this block and ends in a later one, with its start.
    /// The chunks of a file don't overlap, so one is enough for each block.
    across: OnceCell<Option<(usize, Vec<u8>)>>,
}

/// A table of block slots or of smaller tables. Each table is allocated on first use.
enum BlockTable {
    Branch { stride: usize, children: Vec<OnceCell<Option<BlockTable>>> },
    Leaf(Vec<Block>),
}

impl BlockTable {
    fn new(file: &File, stride: usize) -> Option<Self> {
        if stride == 1 {
            let mut blocks = file.reserve(TABLE_SIZE)?;
            blocks.resize_with(TABLE_SIZE, Block::default);
            Some(Self::Leaf(blocks))
        } else {
            let mut children = file.reserve(TABLE_SIZE)?;
            children.resize_with(TABLE_SIZE, OnceCell::new);
            Some(Self::Branch { stride, children })
        }
    }

    fn block(&self, file: &File, index: usize) -> Option<&Block> {
        match self {
            Self::Leaf(blocks) => blocks.get(index),
            Self::Branch { stride, children } => {
                let next = stride / TABLE_SIZE;
                let child = children.get(index / stride)?.get_or_init(|| Self::new(file, next));
                child.as_ref()?.block(file, index % stride)
            }
        }
    }
}

impl<'a> Cached<'a> {
    pub(crate) fn new(bytes: impl Into<Bytes<'a>>) -> Self {
        Cached { bytes: bytes.into(), blocks: OnceCell::new(), across: Default::default(), whole: OnceCell::new() }
    }

    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The bytes without what is kept of them.
    pub(crate) fn uncached(&self) -> Bytes<'a> {
        self.bytes
    }

    /// The bytes of `at`, or `None` when the file ends before them or they can't be read.
    pub(crate) fn get(&self, at: Range<usize>) -> Option<&[u8]> {
        let file = match self.bytes {
            Bytes::Memory(bytes) => return bytes.get(at),
            Bytes::File(file) => file,
        };
        if at.start > at.end || at.end > file.len {
            return None;
        }
        if at.is_empty() {
            return Some(&[]);
        }
        if let Some(whole) = self.whole.get() {
            return whole.as_ref()?.get(at);
        }
        let table = self.blocks.get_or_init(|| {
            let last = (file.len - 1) / BLOCK;
            let stride = TABLE_SIZE.pow(last.checked_ilog(TABLE_SIZE).unwrap_or(0));
            BlockTable::new(file, stride)
        });
        let block = table.as_ref()?.block(file, at.start / BLOCK)?;
        let start = at.start - at.start % BLOCK;
        if at.end - start <= BLOCK {
            let bytes = block.bytes.get_or_init(|| file.read(start..start + BLOCK.min(file.len - start)));
            return bytes.as_ref()?.get(at.start - start..at.end - start);
        }
        if let Some(across) = block.across.get() {
            let (from, bytes) = across.as_ref()?;
            if let Some(bytes) = at.start.checked_sub(*from).and_then(|skip| bytes.get(skip..skip + at.len())) {
                return Some(bytes);
            }
        } else {
            let taken = self.across.get().saturating_add(at.len());
            if taken <= file.len {
                self.across.set(taken);
                let across = block.across.get_or_init(|| Some((at.start, file.read(at)?)));
                return across.as_ref().map(|(_, bytes)| bytes.as_slice());
            }
        }
        self.whole.get_or_init(|| file.read(0..file.len)).as_ref()?.get(at)
    }

    /// The four bytes at `at`, of one block or two.
    pub(crate) fn four(&self, at: usize) -> Option<[u8; 4]> {
        self.array(at)
    }

    /// Reads a short field through the block cache, even when it crosses a block boundary.
    pub(crate) fn array<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        let end = at.checked_add(N)?;
        // Where the second block starts, or the end when one block holds the whole field.
        let split = (at / BLOCK + 1).saturating_mul(BLOCK).min(end);
        let (first, second) = (self.get(at..split)?, self.get(split..end)?);
        let mut out = [0; N];
        for (to, from) in out.iter_mut().zip(first.iter().chain(second)) {
            *to = *from;
        }
        Some(out)
    }

    /// The u32 at `at`.
    pub(crate) fn u32_at(&self, at: usize) -> Option<u32> {
        self.four(at).map(u32::from_le_bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A file that counts the bytes read of it and fails once `allowed` runs out.
    struct Counted {
        bytes: Vec<u8>,
        read: Cell<usize>,
        allowed: usize,
    }

    impl Counted {
        fn new(len: usize, allowed: usize) -> Self {
            Counted { bytes: (0..len).map(|i| (i % 251) as u8).collect(), read: Cell::new(0), allowed }
        }
    }

    impl ReadAt for Counted {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }

        fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
            self.read.set(self.read.get() + out.len());
            if self.read.get() > self.allowed {
                return Err(io::Error::other("no more"));
            }
            let at = offset as usize;
            out.copy_from_slice(&self.bytes[at..at + out.len()]);
            Ok(())
        }
    }

    #[test]
    fn a_large_file_needs_only_the_blocks_it_reads() {
        struct Sparse(Cell<usize>);

        impl ReadAt for Sparse {
            fn len(&self) -> u64 {
                usize::MAX as u64
            }

            fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
                self.0.set(self.0.get() + out.len());
                assert!(self.0.get() <= 2 * BLOCK);
                out.fill(u8::from(offset != 0));
                Ok(())
            }
        }

        let source = Sparse(Cell::new(0));
        let file = File::new(&source, usize::MAX);
        let cached = Cached::new(Bytes::File(&file));
        let first = cached.get(0..1).unwrap();
        assert_eq!(cached.get(usize::MAX - 1..usize::MAX), Some([1].as_slice()));
        assert_eq!(first, &[0]);
        assert_eq!(cached.get(0..1), Some(first));
        assert_eq!(source.0.get(), 2 * BLOCK - 1);
    }

    #[test]
    fn ranges_in_and_across_blocks_are_those_of_the_file() {
        let source = Counted::new(5 * BLOCK + 100, usize::MAX);
        let file = File::new(&source, source.bytes.len());
        let cached = Cached::new(Bytes::File(&file));
        let len = source.bytes.len();
        let ranges = [0..12, 0..BLOCK, 20..20, BLOCK - 4..BLOCK + 4, 2 * BLOCK - 1..4 * BLOCK, 3 * BLOCK..3 * BLOCK + 9, len - 3..len, len..len];
        for at in ranges {
            assert_eq!(cached.get(at.clone()), source.bytes.get(at.clone()), "{at:?}");
        }
        assert_eq!(cached.get(len - 3..len + 1), None);
        assert_eq!(cached.four(len - 3), None);
        for at in BLOCK - 5..BLOCK + 2 {
            assert_eq!(cached.four(at).unwrap(), source.bytes[at..at + 4], "{at}");
        }
        // A range that was read, or that lies in one, is not read again.
        let read = source.read.get();
        for at in [2 * BLOCK - 1..4 * BLOCK, 2 * BLOCK - 1..4 * BLOCK - 1, 7..BLOCK] {
            assert_eq!(cached.get(at.clone()), source.bytes.get(at.clone()), "{at:?}");
        }
        assert_eq!(source.read.get(), read);
    }

    #[test]
    fn a_range_of_most_of_the_file_is_read_once() {
        let source = Counted::new(5 * BLOCK, usize::MAX);
        let file = File::new(&source, source.bytes.len());
        let cached = Cached::new(Bytes::File(&file));
        let most = 10..4 * BLOCK;
        for _ in 0..3 {
            assert_eq!(cached.get(most.clone()), source.bytes.get(most.clone()));
        }
        assert_eq!(source.read.get(), most.len());
    }

    #[test]
    fn overlapping_ranges_read_the_file_whole_once() {
        let source = Counted::new(8 * BLOCK, usize::MAX);
        let file = File::new(&source, source.bytes.len());
        let cached = Cached::new(Bytes::File(&file));
        let len = source.bytes.len();
        for at in (0..2 * BLOCK).rev().step_by(100) {
            assert_eq!(cached.get(at..len), source.bytes.get(at..len), "{at}");
        }
        assert!(source.read.get() <= 3 * len, "{} bytes read of {len}", source.read.get());
    }

    #[test]
    fn nothing_is_read_after_a_read_failed() {
        let source = Counted::new(4 * BLOCK, BLOCK);
        let file = File::new(&source, source.bytes.len());
        let cached = Cached::new(Bytes::File(&file));
        assert!(cached.get(0..8).is_some());
        assert_eq!(cached.get(BLOCK..BLOCK + 8), None);
        let read = source.read.get();
        assert_eq!((cached.get(2 * BLOCK..2 * BLOCK + 8), cached.get(5..3 * BLOCK)), (None, None));
        assert_eq!(cached.get(0..8), source.bytes.get(0..8));
        let mut part = Bytes::File(&file).part(0..100).unwrap();
        assert!(io::Read::read(&mut part, &mut [0; 10]).is_err());
        assert_eq!(source.read.get(), read);
        assert_eq!(file.into_error().unwrap().to_string(), "no more");
    }

    #[test]
    fn nothing_is_reserved_after_a_read_failed() {
        let source = Counted::new(1, 0);
        let file = File::new(&source, source.bytes.len());
        assert_eq!(file.read(0..1), None);
        assert_eq!(file.reserve::<u8>(1), None);
        assert_eq!(file.into_error().unwrap().to_string(), "no more");
    }
}
