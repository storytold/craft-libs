//! Random-access byte sources: what the demuxers read from. One trait for every container, so a
//! file, buffer or custom source implements it once.

#![warn(missing_docs)]

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

/// Random-access, read-only byte source (file, in-memory buffer, web Blob…).
///
/// Implementations serve reads at arbitrary offsets through `&self`. `isobmff::ByteSource`,
/// `matroska::ByteSource` and `ogg::ByteSource` are this trait.
pub trait ByteSource {
    /// Total length in bytes.
    fn len(&self) -> u64;
    /// Fill `buf` entirely with bytes starting at `offset`; fail with `UnexpectedEof` if past the end.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    /// True if the source holds no bytes.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn eof() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "read past end of byte source")
}

/// The largest unit a demuxer reads whole into memory (a PES unit, a Matroska sample, a Bink
/// frame, an ISO BMFF sample). The biggest real units are intra pictures (a few MB at 4K/8K
/// broadcast rates); a damaged size field must not be able to make one read allocate unboundedly.
/// A unit larger than this is refused, never read in pieces.
pub const MAX_UNIT_BYTES: u32 = 128 << 20;

/// Why a checked whole-unit read ([`read_into`]) refused. Each demuxer maps it to its own error
/// type, as it already maps `io::Error`.
#[derive(Debug)]
pub(crate) enum ReadIntoError {
    /// The range runs past the end the source reports now (it may have shrunk since open).
    PastEnd,
    /// The unit is larger than the read's limit ([`MAX_UNIT_BYTES`] unless the caller sets one).
    TooLarge,
    /// The allocation for the unit could not be reserved.
    Reserve,
    /// The source's read failed.
    Io(io::Error),
}

impl From<io::Error> for ReadIntoError {
    fn from(e: io::Error) -> Self {
        ReadIntoError::Io(e)
    }
}

/// Append `len` bytes read from `src` at `offset` to `out`, checked before anything is allocated:
/// a unit over [`MAX_UNIT_BYTES`] is [`ReadIntoError::TooLarge`], a range past the end the source
/// reports now is [`ReadIntoError::PastEnd`] (both refused without touching `src`), and the
/// reservation is fallible — a unit can be up to 4 GiB on paper, and on a 32-bit target a size
/// past `isize::MAX` cannot be asked for at all: an error, not a panic.
pub(crate) fn read_into<S: ByteSource + ?Sized>(src: &S, offset: u64, len: u64, out: &mut Vec<u8>) -> Result<(), ReadIntoError> {
    read_into_within(src, offset, len, out, u64::from(MAX_UNIT_BYTES))
}

/// [`read_into`] with an explicit `limit` for a unit whose caller allows more than [`MAX_UNIT_BYTES`]:
/// ISO BMFF header boxes (`moov`, `moof`) keep their own 1 GiB cap.
pub(crate) fn read_into_within<S: ByteSource + ?Sized>(src: &S, offset: u64, len: u64, out: &mut Vec<u8>, limit: u64) -> Result<(), ReadIntoError> {
    if len > limit {
        return Err(ReadIntoError::TooLarge);
    }
    let end = offset.checked_add(len).ok_or(ReadIntoError::PastEnd)?;
    if end > src.len() {
        return Err(ReadIntoError::PastEnd);
    }
    let len = usize::try_from(len).map_err(|_| ReadIntoError::TooLarge)?;
    out.try_reserve_exact(len).map_err(|_| ReadIntoError::Reserve)?;
    let start = out.len();
    out.resize(start + len, 0);
    src.read_at(offset, &mut out[start..])?;
    Ok(())
}

impl ByteSource for [u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let start = usize::try_from(offset).map_err(|_| eof())?;
        let end = start.checked_add(buf.len()).ok_or_else(eof)?;
        let src = self.get(start..end).ok_or_else(eof)?;
        buf.copy_from_slice(src);
        Ok(())
    }
}

impl ByteSource for Vec<u8> {
    fn len(&self) -> u64 {
        self.as_slice().len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.as_slice().read_at(offset, buf)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for &T {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        (**self).read_at(offset, buf)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for Arc<T> {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        (**self).read_at(offset, buf)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for Box<T> {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        (**self).read_at(offset, buf)
    }
}

/// Past the largest offset a file can have (`i64::MAX`), where the OS would fail with
/// `InvalidInput` instead of reporting the end of the file.
#[cfg(not(target_arch = "wasm32"))]
fn past_file_offsets(offset: u64, len: usize) -> bool {
    offset.checked_add(len as u64).is_none_or(|e| e > i64::MAX as u64)
}

/// A file read in place. `len` asks the file system each time, and a failure there reads as an
/// empty file; [`ReadSeekSource`] takes the length once and reports a failure when it is made.
#[cfg(not(target_arch = "wasm32"))]
impl ByteSource for std::fs::File {
    fn len(&self) -> u64 {
        self.metadata().map(|m| m.len()).unwrap_or(0)
    }
    #[cfg(unix)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if past_file_offsets(offset, buf.len()) {
            return Err(eof());
        }
        std::os::unix::fs::FileExt::read_exact_at(self, buf, offset)
    }
    #[cfg(windows)]
    fn read_at(&self, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
        use std::os::windows::fs::FileExt;
        if past_file_offsets(offset, buf.len()) {
            return Err(eof());
        }
        while !buf.is_empty() {
            let n = self.seek_read(buf, offset)?;
            if n == 0 {
                return Err(eof());
            }
            offset += n as u64;
            buf = &mut buf[n..];
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if past_file_offsets(offset, buf.len()) {
            return Err(eof());
        }
        let mut f = self;
        f.seek(SeekFrom::Start(offset))?;
        f.read_exact(buf)
    }
}

/// Adapts any `Read + Seek` (e.g. `BufReader<File>`, `Cursor<Vec<u8>>`) into a [`ByteSource`].
///
/// The length is taken once at construction; the stream position is tracked so sequential reads
/// do not issue redundant seeks. The reader sits behind a mutex, so the source is `Send + Sync`
/// whenever `R` is `Send` and can be shared across threads.
pub struct ReadSeekSource<R> {
    inner: Mutex<(R, u64)>,
    len: u64,
}

impl<R: Read + Seek> ReadSeekSource<R> {
    /// Wrap a reader; seeks to the end once to learn the length.
    pub fn new(mut r: R) -> io::Result<Self> {
        let len = r.seek(SeekFrom::End(0))?;
        Ok(Self { inner: Mutex::new((r, len)), len })
    }
    /// Unwrap the reader.
    pub fn into_inner(self) -> R {
        // A poisoned lock only means a read panicked in another thread; the reader is still usable.
        self.inner.into_inner().unwrap_or_else(|e| e.into_inner()).0
    }
}

impl<R: Read + Seek> ByteSource for ReadSeekSource<R> {
    fn len(&self) -> u64 {
        self.len
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if offset.checked_add(buf.len() as u64).is_none_or(|e| e > self.len) {
            return Err(eof());
        }
        let mut g = self.inner.lock().unwrap_or_else(|e| {
            // a read panicked in another thread and may have moved the reader; force a seek
            let mut g = e.into_inner();
            g.1 = u64::MAX;
            self.inner.clear_poison();
            g
        });
        let (r, pos) = &mut *g;
        if *pos != offset {
            *pos = u64::MAX; // unknown until the seek succeeds
            r.seek(SeekFrom::Start(offset))?;
            *pos = offset;
        }
        let res = r.read_exact(buf);
        match res {
            Ok(()) => {
                *pos = offset + buf.len() as u64;
                Ok(())
            }
            Err(e) => {
                *pos = u64::MAX; // unknown; force a seek next time
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Reports `len` bytes (however many it really serves) and counts reads.
    struct Fake {
        len: u64,
        reads: Cell<usize>,
    }

    impl ByteSource for Fake {
        fn len(&self) -> u64 {
            self.len
        }
        fn read_at(&self, _offset: u64, buf: &mut [u8]) -> io::Result<()> {
            self.reads.set(self.reads.get() + 1);
            buf.fill(0xAB);
            Ok(())
        }
    }

    #[test]
    fn read_into_refuses_an_over_limit_unit_without_reading() {
        let src = Fake { len: 1 << 33, reads: Cell::new(0) };
        let mut out = Vec::new();
        let err = read_into(&src, 0, u64::from(MAX_UNIT_BYTES) + 1, &mut out).unwrap_err();
        assert!(matches!(err, ReadIntoError::TooLarge), "{err:?}");
        assert_eq!(src.reads.get(), 0, "nothing was read");
        assert!(out.is_empty(), "nothing was allocated for the unit");
    }

    #[test]
    fn read_into_refuses_a_range_past_the_reported_end_without_reading() {
        // The reported length is the one at read time: a source that shrank since open refuses here.
        let src = Fake { len: 10, reads: Cell::new(0) };
        let mut out = Vec::new();
        let err = read_into(&src, 8, 4, &mut out).unwrap_err();
        assert!(matches!(err, ReadIntoError::PastEnd), "{err:?}");
        assert_eq!(src.reads.get(), 0, "nothing was read");
        assert!(out.is_empty());
    }

    #[test]
    fn read_into_appends_after_what_is_already_there() {
        let src = Fake { len: 100, reads: Cell::new(0) };
        let mut out = vec![9u8];
        read_into(&src, 2, 3, &mut out).unwrap();
        assert_eq!(out, [9, 0xAB, 0xAB, 0xAB]);
        assert_eq!(src.reads.get(), 1);
    }
}
