//! Unpacking an entry for [`super::SeekableArchive::verify`].
//!
//! `zip` stops at the end of a DEFLATE stream and does not tell how much of the entry's data the stream used.
//! Here the stream is unpacked from the raw data, so its end can be compared with the end of the data.

use std::io::{self, BufReader, Read};

use flate2::Crc;
use flate2::bufread::DeflateDecoder;
use zip::read::ZipFile;

/// The unpacked bytes of one entry.
pub(super) enum Unpacker<'a, R: Read> {
    /// An entry that `zip` unpacks. The read that returns 0 compares the checksum.
    Zip(ZipFile<'a, R>),
    /// The raw data of a deflated entry. [`Unpacker::finish`] compares the checksum.
    Deflate { stream: DeflateDecoder<BufReader<ZipFile<'a, R>>>, crc: Crc },
}

impl<'a, R: Read> Unpacker<'a, R> {
    /// Unpack `raw`, a deflated entry that is not encrypted and was opened without decompression.
    pub(super) fn deflate(raw: ZipFile<'a, R>) -> Self {
        Self::Deflate { stream: DeflateDecoder::new(BufReader::new(raw)), crc: Crc::new() }
    }

    /// The entry, for what the central directory says about it.
    pub(super) fn entry(&self) -> &ZipFile<'a, R> {
        match self {
            Self::Zip(entry) => entry,
            Self::Deflate { stream, .. } => stream.get_ref().get_ref(),
        }
    }

    /// Check what is known only after a read has returned 0: that the DEFLATE stream ended where the entry's
    /// data ends, and that the checksum is the declared one.
    pub(super) fn finish(&self) -> Result<(), String> {
        let Self::Deflate { stream, crc } = self else { return Ok(()) };
        let (used, declared) = (stream.total_in(), self.entry().compressed_size());
        if used != declared {
            return Err(format!("the DEFLATE stream ends after {used} bytes, and the entry declares {declared} compressed bytes"));
        }
        if crc.sum() != self.entry().crc32() {
            return Err("the checksum of the unpacked bytes is not the declared one".into());
        }
        Ok(())
    }
}

impl<R: Read> Read for Unpacker<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Zip(entry) => entry.read(buf),
            Self::Deflate { stream, crc } => {
                let n = stream.read(buf)?;
                crc.update(&buf[..n]);
                Ok(n)
            }
        }
    }
}
