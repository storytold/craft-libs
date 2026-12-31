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
    /// Asked before a reader that supports it (`craft-affinity`) allocates `bytes` bytes for what it
    /// makes of the source. An error ends the read as one of [`ByteSource::read_at`] does, so a
    /// caller can stop a read that the free memory has no room for.
    ///
    /// By default every allocation may go ahead. A source that wraps another one passes the call on.
    fn check_memory(&self, bytes: usize) -> io::Result<()> {
        let _ = bytes;
        Ok(())
    }
}

fn eof() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "read past end of byte source")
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
        self.len() as u64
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
    fn check_memory(&self, bytes: usize) -> io::Result<()> {
        (**self).check_memory(bytes)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for Arc<T> {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        (**self).read_at(offset, buf)
    }
    fn check_memory(&self, bytes: usize) -> io::Result<()> {
        (**self).check_memory(bytes)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for Box<T> {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        (**self).read_at(offset, buf)
    }
    fn check_memory(&self, bytes: usize) -> io::Result<()> {
        (**self).check_memory(bytes)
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

    #[test]
    fn a_reference_an_arc_and_a_box_pass_on_the_question_for_memory() {
        struct Full;
        impl ByteSource for Full {
            fn len(&self) -> u64 {
                0
            }
            fn read_at(&self, _: u64, _: &mut [u8]) -> io::Result<()> {
                Err(eof())
            }
            fn check_memory(&self, bytes: usize) -> io::Result<()> {
                if bytes > 1 { Err(io::ErrorKind::OutOfMemory.into()) } else { Ok(()) }
            }
        }
        fn answers(source: impl ByteSource) -> [bool; 2] {
            [1, 2].map(|bytes| source.check_memory(bytes).is_ok())
        }
        assert_eq!(answers(&Full), [true, false]);
        assert_eq!(answers(Arc::new(Full)), [true, false]);
        assert_eq!(answers(Box::new(Full)), [true, false]);
        assert_eq!(answers(vec![0u8]), [true, true], "by default every allocation may go ahead");
    }
}
