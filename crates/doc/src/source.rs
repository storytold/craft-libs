//! What a bundle is read from: a buffer that holds the whole file, or a [`ByteSource`] asked for
//! the ranges that are needed.

use std::borrow::Cow;
use std::cell::RefCell;
use std::io::{self, Read};

use craft_media::ByteSource;

use crate::cancel::{self, Control};
use crate::{Error, malformed};

/// The bytes of a file.
#[derive(Clone, Copy)]
pub(crate) enum Src<'a> {
    Bytes(&'a [u8]),
    Ranges(&'a dyn ByteSource),
}

fn truncated() -> Error {
    malformed("truncated ZIP archive")
}

impl<'a> Src<'a> {
    /// The size of the file.
    pub(crate) fn len(self) -> u64 {
        match self {
            Src::Bytes(bytes) => bytes.len() as u64,
            Src::Ranges(source) => source.len(),
        }
    }

    /// Where the `len` bytes at `at` end, when they are in the file.
    pub(crate) fn end_of(self, at: u64, len: u64) -> Option<u64> {
        at.checked_add(len).filter(|&end| end <= self.len())
    }

    /// The `len` bytes at `at`, which are checked to be in the file before anything is allocated.
    /// `control` is asked before each part that is read from a [`ByteSource`].
    pub(crate) fn range(self, at: u64, len: usize, control: Option<&Control<'_>>) -> Result<Cow<'a, [u8]>, Error> {
        self.end_of(at, len as u64).ok_or_else(truncated)?;
        match self {
            Src::Bytes(bytes) => {
                let at = usize::try_from(at).map_err(|_| truncated())?;
                bytes.get(at..at + len).map(Cow::Borrowed).ok_or_else(truncated)
            }
            Src::Ranges(source) => {
                let mut out = vec![0; len];
                let mut at = at;
                for part in out.chunks_mut(cancel::CHUNK) {
                    cancel::check(control)?;
                    source.read_at(at, part).map_err(|e| Error::Read(e.to_string()))?;
                    at += part.len() as u64;
                }
                Ok(Cow::Owned(out))
            }
        }
    }
}

/// The bytes from `at` to `end` of a [`Src`] in order.
pub(crate) struct Reader<'a> {
    pub(crate) src: Src<'a>,
    pub(crate) at: u64,
    pub(crate) end: u64,
    /// Set to why the source could not be read. A decoder reports it as damaged data.
    pub(crate) failed: &'a RefCell<Option<String>>,
}

impl Read for Reader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = usize::try_from(self.end - self.at).unwrap_or(usize::MAX).min(out.len());
        let Some(out) = out.get_mut(..n).filter(|out| !out.is_empty()) else { return Ok(0) };
        let read = match self.src {
            Src::Bytes(bytes) => bytes.read_at(self.at, out),
            Src::Ranges(source) => source.read_at(self.at, out),
        };
        if let Err(e) = read {
            *self.failed.borrow_mut() = Some(e.to_string());
            // `Interrupted` would make the caller try again.
            return Err(io::Error::other(e));
        }
        self.at += n as u64;
        Ok(n)
    }
}
