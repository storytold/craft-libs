//! What the archive reads from: a buffer that holds the whole file, or a [`ByteSource`] asked for
//! the ranges that are needed.

use std::borrow::Cow;
use std::fmt;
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
}

impl fmt::Debug for Src<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Bytes(_) => "Bytes",
            Self::Ranges(_) => "Ranges",
        };
        f.debug_tuple(name).field(&self.len()).finish()
    }
}

impl<'a> Src<'a> {
    /// The size of the file.
    pub(crate) fn len(self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::Ranges(source) => source.len(),
        }
    }

    /// The `len` bytes at `at`, which are checked to be in the file before anything is allocated.
    pub(crate) fn range(self, at: u64, len: usize) -> Result<Cow<'a, [u8]>, Error> {
        let end = at.checked_add(len as u64).ok_or(Error::Malformed("length overflow"))?;
        if end > self.len() {
            return Err(Error::Malformed("truncated data"));
        }
        match self {
            Self::Bytes(bytes) => {
                let at = usize::try_from(at).map_err(|_| Error::Malformed("offset beyond addressable memory"))?;
                bytes.get(at..at + len).map(Cow::Borrowed).ok_or(Error::Malformed("truncated data"))
            }
            Self::Ranges(source) => {
                let mut out = vec![0; len];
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
            Src::Bytes(bytes) => bytes.read_at(self.at, out),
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
            Src::Bytes(_) => left,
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
