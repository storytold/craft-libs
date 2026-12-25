//! Byte access for both the borrowed and seekable readers.
use crate::{Error, Result};
use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

type ReadAt = dyn Fn(u64, &mut [u8]) -> std::io::Result<()> + Send + Sync;

#[derive(Clone)]
pub(super) enum Input<'a> {
    Bytes(&'a [u8]),
    Reader { len: usize, read_at: Arc<ReadAt> },
}

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Input").field("len", &self.len()).finish()
    }
}

impl<'a> Input<'a> {
    pub(super) fn reader<R: Read + Seek + Send + 'static>(mut reader: R) -> Result<Self> {
        let len = reader.seek(SeekFrom::End(0)).map_err(io_error)?;
        let len = usize::try_from(len).map_err(|_| Error::LimitExceeded("file exceeds addressable size".into()))?;
        let reader = Mutex::new(reader);
        Ok(Self::Reader {
            len,
            read_at: Arc::new(move |at, buf| {
                let mut reader = reader.lock().map_err(|_| std::io::Error::other("reader lock poisoned"))?;
                reader.seek(SeekFrom::Start(at))?;
                reader.read_exact(buf)
            }),
        })
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Reader { len, .. } => *len,
        }
    }

    pub(super) fn range(&self, start: usize, end: usize) -> Result<Cow<'_, [u8]>> {
        if start > end || end > self.len() {
            return Err(Error::Invalid("byte range outside file".into()));
        }
        match self {
            Self::Bytes(bytes) => Ok(Cow::Borrowed(&bytes[start..end])),
            Self::Reader { read_at, .. } => {
                let mut buf = vec![0; end - start];
                read_at(start as u64, &mut buf).map_err(io_error)?;
                Ok(Cow::Owned(buf))
            }
        }
    }
}

pub(super) fn io_error(err: std::io::Error) -> Error {
    Error::Io(err.to_string())
}
