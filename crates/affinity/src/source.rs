//! What the archive reads from: a buffer that holds the whole file, or a [`ByteSource`] asked for
//! the ranges that are needed.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::io::{self, Read};

use craft_media::ByteSource;

use crate::Error;

/// Least and most bytes that [`Walk`] asks a [`ByteSource`] for at a time.
const WINDOW: std::ops::RangeInclusive<usize> = 512..=64 << 10;

/// The bytes of a file.
#[derive(Clone, Copy)]
pub(crate) enum Src<'a> {
    Bytes(&'a [u8]),
    /// `Sync`, so an archive can be sent to and shared with other threads.
    Ranges(&'a (dyn ByteSource + Sync)),
    /// Bytes unpacked from a file that is read by ranges, whose source is still asked for memory.
    Unpacked(&'a [u8], &'a (dyn ByteSource + Sync)),
}

impl fmt::Debug for Src<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Bytes(_) => "Bytes",
            Self::Ranges(_) => "Ranges",
            Self::Unpacked(..) => "Unpacked",
        };
        f.debug_tuple(name).field(&self.len()).finish()
    }
}

impl<'a> Src<'a> {
    /// The size of the file.
    pub(crate) fn len(self) -> u64 {
        match self {
            Self::Bytes(bytes) | Self::Unpacked(bytes, _) => bytes.len() as u64,
            Self::Ranges(source) => source.len(),
        }
    }

    /// `bytes`, which were unpacked from this file.
    pub(crate) fn unpacked<'b>(self, bytes: &'b [u8]) -> Src<'b>
    where
        'a: 'b,
    {
        match self {
            Self::Bytes(_) => Src::Bytes(bytes),
            Self::Ranges(source) | Self::Unpacked(_, source) => Src::Unpacked(bytes, source),
        }
    }

    /// Asks the source of a file that is read by ranges whether `bytes` bytes may be allocated
    /// ([`ByteSource::check_memory`]).
    pub(crate) fn check_memory(self, bytes: usize) -> Result<(), Error> {
        match self {
            Self::Bytes(_) => Ok(()),
            Self::Ranges(source) | Self::Unpacked(_, source) => source.check_memory(bytes).map_err(|e| Error::Io(e.kind())),
        }
    }

    /// Makes room in `out` for exactly `more` items, after asking for the whole of the new buffer.
    pub(crate) fn reserve<T>(self, out: &mut Vec<T>, more: usize) -> Result<(), Error> {
        Room { src: self, left: 0, step: 0 }.reserve(out, more)
    }

    /// `len` zero bytes.
    pub(crate) fn zeroed(self, len: usize) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        self.reserve(&mut out, len)?;
        out.resize(len, 0);
        Ok(out)
    }

    /// A copy of `bytes`.
    pub(crate) fn copy(self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        Room { src: self, left: 0, step: 0 }.bytes(bytes)
    }

    /// Memory for many small things, for which the source is asked by the mebibyte.
    pub(crate) fn room(self) -> Room<'a> {
        Room { src: self, left: 0, step: ROOM_STEP }
    }

    /// The `len` bytes at `at`, which are checked to be in the file before anything is allocated.
    pub(crate) fn range(self, at: u64, len: usize) -> Result<Cow<'a, [u8]>, Error> {
        let end = at.checked_add(len as u64).ok_or(Error::Malformed("length overflow"))?;
        if end > self.len() {
            return Err(Error::Malformed("truncated data"));
        }
        match self {
            Self::Bytes(bytes) | Self::Unpacked(bytes, _) => {
                let at = usize::try_from(at).map_err(|_| Error::Malformed("offset beyond addressable memory"))?;
                bytes.get(at..at + len).map(Cow::Borrowed).ok_or(Error::Malformed("truncated data"))
            }
            Self::Ranges(source) => {
                let mut out = self.zeroed(len)?;
                source.read_at(at, &mut out).map_err(|e| Error::Io(e.kind()))?;
                Ok(Cow::Owned(out))
            }
        }
    }

    /// The first `len` bytes, or all of a shorter file.
    pub(crate) fn head(self, len: usize) -> Result<Cow<'a, [u8]>, Error> {
        self.range(0, usize::try_from(self.len()).unwrap_or(usize::MAX).min(len))
    }

    /// Reads the `len` bytes at `at` in order, which are checked to be in the file.
    pub(crate) fn reader(self, at: u64, len: u64) -> Result<SrcReader<'a>, Error> {
        let end = at.checked_add(len).ok_or(Error::Malformed("length overflow"))?;
        if end > self.len() {
            return Err(Error::Malformed("truncated data"));
        }
        Ok(SrcReader { src: self, at, end, failed: None })
    }
}

/// The bytes that a [`Room`] for many small things asks for at a time.
const ROOM_STEP: usize = 1 << 20;
/// An allocation failed.
pub(crate) const NO_MEMORY: Error = Error::Io(io::ErrorKind::OutOfMemory);

/// Memory for what is made of a file. The source is asked before anything is allocated
/// ([`ByteSource::check_memory`]), and an allocation that still fails is an error, not an abort.
pub(crate) struct Room<'a> {
    src: Src<'a>,
    /// Bytes the source was asked for and that are not allocated yet.
    left: usize,
    /// The bytes the source is asked for at a time for allocations smaller than that. 0 asks for each one.
    step: usize,
}

impl Room<'_> {
    /// Asks for `bytes` bytes: those of a large allocation by themselves, and those of a small one
    /// unless what was asked for before still covers them.
    pub(crate) fn ask(&mut self, bytes: usize) -> Result<(), Error> {
        if bytes >= self.step {
            return self.src.check_memory(bytes);
        }
        if bytes > self.left {
            self.src.check_memory(self.step)?;
            self.left = self.step;
        }
        self.left -= bytes;
        Ok(())
    }

    /// Makes room in `out` for exactly `more` items.
    pub(crate) fn reserve<T>(&mut self, out: &mut Vec<T>, more: usize) -> Result<(), Error> {
        if more <= out.capacity() - out.len() {
            return Ok(());
        }
        let items = out.len().checked_add(more).ok_or(NO_MEMORY)?;
        self.ask(items.checked_mul(size_of::<T>()).ok_or(NO_MEMORY)?)?;
        out.try_reserve_exact(more).map_err(|_| NO_MEMORY)
    }

    /// Adds one item to `out`, which doubles when it is full.
    pub(crate) fn push<T>(&mut self, out: &mut Vec<T>, item: T) -> Result<(), Error> {
        if out.len() == out.capacity() {
            self.reserve(out, out.len().max(4))?;
        }
        out.push(item);
        Ok(())
    }

    /// Moves the items of `more` to the end of `out`, which at least doubles when they don't fit.
    pub(crate) fn append<T>(&mut self, out: &mut Vec<T>, mut more: Vec<T>) -> Result<(), Error> {
        if out.is_empty() {
            *out = more;
            return Ok(());
        }
        if more.len() > out.capacity() - out.len() {
            self.reserve(out, more.len().max(out.len()))?;
        }
        out.append(&mut more);
        Ok(())
    }

    /// Puts `value` in `map`, which doubles when it is full.
    pub(crate) fn insert<K: Eq + Hash, V>(&mut self, map: &mut HashMap<K, V>, key: K, value: V) -> Result<(), Error> {
        if map.len() == map.capacity() {
            // `HashMap::insert` grows a full table also for a key that is in it.
            if let Some(old) = map.get_mut(&key) {
                *old = value;
                return Ok(());
            }
            // A table is a power of two in size, filled to seven eighths, with one more byte for each slot.
            // The extra 64 bytes cover the trailing control group and alignment padding.
            let slots = map.len().checked_mul(2).and_then(|n| n.max(4).checked_next_power_of_two()).ok_or(NO_MEMORY)?;
            self.ask(slots.checked_mul(size_of::<(K, V)>() + 1).and_then(|n| n.checked_add(64)).ok_or(NO_MEMORY)?)?;
            map.try_reserve(1).map_err(|_| NO_MEMORY)?;
        }
        map.insert(key, value);
        Ok(())
    }

    /// A copy of `bytes`.
    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        self.reserve(&mut out, bytes.len())?;
        out.extend_from_slice(bytes);
        Ok(out)
    }

    /// `bytes` as text, with U+FFFD in place of what is not UTF-8 ([`String::from_utf8_lossy`]).
    pub(crate) fn text(&mut self, bytes: &[u8]) -> Result<String, Error> {
        self.text_checked(bytes, |_| Ok(()))
    }

    /// Decodes text after checking its UTF-8 length without allocating.
    pub(crate) fn text_checked(&mut self, bytes: &[u8], check: impl FnOnce(usize) -> Result<(), Error>) -> Result<String, Error> {
        let mut out = String::new();
        let reserve = |out: &mut String, len: usize| {
            check(len)?;
            self.ask(len)?;
            out.try_reserve_exact(len).map_err(|_| NO_MEMORY)
        };
        if let Ok(text) = std::str::from_utf8(bytes) {
            reserve(&mut out, text.len())?;
            out.push_str(text);
            return Ok(out);
        }
        let cut = char::REPLACEMENT_CHARACTER;
        let len = bytes.utf8_chunks().try_fold(0usize, |len, chunk| {
            let replacement = if chunk.invalid().is_empty() { 0 } else { cut.len_utf8() };
            len.checked_add(chunk.valid().len()).and_then(|n| n.checked_add(replacement)).ok_or(NO_MEMORY)
        })?;
        reserve(&mut out, len)?;
        for chunk in bytes.utf8_chunks() {
            out.push_str(chunk.valid());
            if !chunk.invalid().is_empty() {
                out.push(cut);
            }
        }
        Ok(out)
    }
}

/// The bytes of one range of a [`Src`] in order.
pub(crate) struct SrcReader<'a> {
    src: Src<'a>,
    at: u64,
    end: u64,
    /// Why the source could not be read. A decoder reports it as damaged data.
    pub(crate) failed: Option<io::ErrorKind>,
}

impl Read for SrcReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = usize::try_from(self.end - self.at).unwrap_or(usize::MAX).min(out.len());
        let Some(out) = out.get_mut(..n).filter(|out| !out.is_empty()) else { return Ok(0) };
        let read = match self.src {
            Src::Bytes(bytes) | Src::Unpacked(bytes, _) => bytes.read_at(self.at, out),
            Src::Ranges(source) => source.read_at(self.at, out),
        };
        if let Err(e) = read {
            self.failed = Some(e.kind());
            // `Interrupted` would make the caller try again.
            return Err(io::Error::other(e));
        }
        self.at += n as u64;
        Ok(n)
    }
}

/// Reads records from one place of a [`Src`] on. Of a [`ByteSource`] it holds one window at a time,
/// which grows while the records follow each other.
pub(crate) struct Walk<'a> {
    src: Src<'a>,
    window: Cow<'a, [u8]>,
    /// Where the window starts in the file.
    start: u64,
    /// The next byte, in the window.
    pos: usize,
    /// The size of the next window.
    step: usize,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(src: Src<'a>, at: u64) -> Self {
        Self { src, window: Cow::Borrowed(&[]), start: at, pos: 0, step: *WINDOW.start() }
    }

    /// The next `n` bytes.
    pub(crate) fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        if self.window.len() - self.pos < n {
            self.fill(n)?;
        }
        let at = self.pos;
        self.pos += n;
        self.window.get(at..self.pos).ok_or(Error::Malformed("truncated data"))
    }

    /// Goes past the next `n` bytes, which are not read when they are outside the window.
    pub(crate) fn skip(&mut self, n: usize) -> Result<(), Error> {
        if self.window.len() - self.pos >= n {
            self.pos += n;
            return Ok(());
        }
        let next = (self.start + self.pos as u64).checked_add(n as u64).ok_or(Error::Malformed("length overflow"))?;
        if next > self.src.len() {
            return Err(Error::Malformed("truncated data"));
        }
        *self = Self::new(self.src, next);
        Ok(())
    }

    /// Moves the window to the next byte, with at least `n` bytes in it.
    fn fill(&mut self, n: usize) -> Result<(), Error> {
        let at = self.start + self.pos as u64;
        let left = self.src.len().checked_sub(at).ok_or(Error::Malformed("truncated data"))?;
        let left = usize::try_from(left).unwrap_or(usize::MAX);
        let size = match self.src {
            Src::Bytes(_) | Src::Unpacked(..) => left,
            Src::Ranges(_) => self.step.min(left),
        };
        self.window = self.src.range(at, size.max(n))?;
        (self.start, self.pos) = (at, 0);
        self.step = (self.step * 2).min(*WINDOW.end());
        Ok(())
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}
