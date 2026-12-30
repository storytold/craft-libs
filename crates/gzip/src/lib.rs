//! Streaming gzip output with optional stored segments.
//!
//! Copyright (c) 2026 ArtCraft Team and the VectorCraft contributors.
//! Extracted from VectorCraft, licensed under MIT OR Apache-2.0.
//!
//! `flush` does not emit a deflate block; call [`Gz::finish`] to complete and flush the
//! stream. After an I/O error, discard the writer: the output may be incomplete.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use flate2::{
    Compress, Compression, Crc, FlushCompress, Status,
    read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder},
    write::{DeflateEncoder, ZlibEncoder},
};
use std::io::{self, Read, Write};

/// Bytes of compressed output gathered before they go to the writer.
const OUT_CHUNK: usize = 64 << 10;

/// A gzip stream, written as [`flate2::write::GzEncoder`] at the default level writes it (the
/// same header and the same data; the deflate blocks are the same too where flate2 deflates with
/// miniz_oxide, not with zlib-rs, which writes them by how the data is fed), except that data which
/// is compressed already ([`Gz::packed`]) is stored as it is: the default level spends a second
/// or more per photo on it for next to nothing, and makes it slower to unpack. Where the level
/// changes the deflate blocks so far end with a sync flush and a fresh compressor writes on,
/// which makes one valid deflate stream that every reader unpacks.
pub struct Gz<W: Write> {
    out: W,
    deflate: Compress,
    /// What `deflate` writes: stored blocks (packed data), else the default level.
    stored: bool,
    crc: Crc,
    buf: Vec<u8>,
    /// Bytes written (unpacked).
    total: u64,
}

impl<W: Write> Gz<W> {
    /// Write a gzip header and construct a writer.
    pub fn new(mut out: W) -> io::Result<Self> {
        // flate2's header for the default level: no name, no time, unknown OS.
        out.write_all(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255])?;
        Ok(Self {
            out,
            deflate: Compress::new(Compression::default(), false),
            stored: false,
            crc: Crc::new(),
            buf: Vec::with_capacity(OUT_CHUNK),
            total: 0,
        })
    }

    /// Run the compressor over `input` with `flush` until it has taken it all (and, flushing,
    /// written everything out).
    fn deflate(&mut self, mut input: &[u8], flush: FlushCompress) -> io::Result<()> {
        loop {
            if self.buf.len() == self.buf.capacity() {
                self.out.write_all(&self.buf)?;
                self.buf.clear();
            }
            let (before_in, before_out) = (self.deflate.total_in(), self.deflate.total_out());
            let status = self.deflate.compress_vec(input, &mut self.buf, flush).map_err(io::Error::other)?;
            let taken = usize::try_from(self.deflate.total_in() - before_in).unwrap_or(input.len()).min(input.len());
            input = input.get(taken..).unwrap_or_default();
            let made = self.deflate.total_out() - before_out;
            let full = self.buf.len() == self.buf.capacity();
            match flush {
                FlushCompress::None if input.is_empty() => return Ok(()),
                FlushCompress::Finish if status == Status::StreamEnd => return Ok(()),
                // A flush is done once it left room in the output.
                FlushCompress::Sync if input.is_empty() && !full => return Ok(()),
                _ => {}
            }
            if taken == 0 && made == 0 && !full {
                return Err(io::Error::other("the compressor made no progress"));
            }
        }
    }

    /// Return the number of uncompressed bytes supplied.
    pub fn written(&self) -> u64 {
        self.total
    }

    /// What is written next is compressed already (stored as it is), or not (compressed at the
    /// default level).
    pub fn packed(&mut self, packed: bool) -> io::Result<()> {
        if packed == self.stored {
            return Ok(());
        }
        self.deflate(&[], FlushCompress::Sync)?;
        self.deflate = Compress::new(if packed { Compression::none() } else { Compression::default() }, false);
        self.stored = packed;
        Ok(())
    }

    /// Complete the gzip trailer and flush the underlying writer.
    pub fn finish(mut self) -> io::Result<()> {
        self.deflate(&[], FlushCompress::Finish)?;
        self.out.write_all(&self.buf)?;
        self.out.write_all(&self.crc.sum().to_le_bytes())?;
        self.out.write_all(&self.crc.amount().to_le_bytes())?;
        self.out.flush()
    }
}

impl<W: Write> Write for Gz<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.total = self.total.checked_add(buf.len() as u64).ok_or_else(|| io::Error::other("uncompressed byte count overflow"))?;
        self.crc.update(buf);
        self.deflate(buf, FlushCompress::None)
    }

    fn flush(&mut self) -> io::Result<()> {
        // Flushing would end a deflate block: the stream is flushed when it is finished.
        Ok(())
    }
}

/// Compression effort for one-shot deflate and zlib encoders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Level {
    Fast,
    #[default]
    Default,
    Best,
}

impl Level {
    fn to_flate2(self) -> Compression {
        match self {
            Level::Fast => Compression::fast(),
            Level::Default => Compression::default(),
            Level::Best => Compression::best(),
        }
    }
}

/// Failure while inflating a raw deflate, zlib, or gzip stream.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InflateError {
    #[error("decompressed stream exceeded {limit}-byte limit")]
    LimitExceeded { limit: usize },
    #[error("decompressed stream produced fewer than {expected} bytes")]
    Truncated { expected: usize },
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn read_bounded(mut reader: impl Read, max_bytes: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let remaining = max_bytes - out.len();
        let want = if remaining == 0 { 1 } else { remaining.min(chunk.len()) };
        match reader.read(&mut chunk[..want]) {
            Ok(0) => return Ok(out),
            Ok(_) if remaining == 0 => return Err(InflateError::LimitExceeded { limit: max_bytes }),
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(InflateError::Io(err)),
        }
    }
}

/// Inflate a raw RFC 1951 deflate stream, failing with [`InflateError::LimitExceeded`] if the
/// uncompressed output exceeds `max_bytes`.
pub fn inflate_raw(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, InflateError> {
    read_bounded(DeflateDecoder::new(input), max_bytes)
}

/// Inflate a raw RFC 1951 deflate stream into an exact-size buffer.
///
/// Returns [`InflateError::Truncated`] when the stream ends before filling `out`, and
/// [`InflateError::LimitExceeded`] when the stream expands past `out.len()`.
pub fn inflate_raw_exact(input: &[u8], out: &mut [u8]) -> Result<(), InflateError> {
    let mut decoder = DeflateDecoder::new(input);
    decoder.read_exact(out).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof { InflateError::Truncated { expected: out.len() } } else { InflateError::Io(err) }
    })?;
    let mut extra = [0u8; 1];
    loop {
        match decoder.read(&mut extra) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err(InflateError::LimitExceeded { limit: out.len() }),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(InflateError::Io(err)),
        }
    }
}

/// Compress `input` as a raw RFC 1951 deflate stream.
pub fn deflate_raw(input: &[u8], level: Level) -> io::Result<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), level.to_flate2());
    encoder.write_all(input)?;
    encoder.finish()
}

/// Inflate a zlib (RFC 1950) stream, failing with [`InflateError::LimitExceeded`] if the
/// uncompressed output exceeds `max_bytes`.
pub fn inflate_zlib(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, InflateError> {
    read_bounded(ZlibDecoder::new(input), max_bytes)
}

/// Compress `input` as a zlib (RFC 1950) stream.
pub fn deflate_zlib(input: &[u8], level: Level) -> io::Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), level.to_flate2());
    encoder.write_all(input)?;
    encoder.finish()
}

/// Inflate a gzip (RFC 1952) stream (including concatenated members), failing with
/// [`InflateError::LimitExceeded`] if the uncompressed output exceeds `max_bytes`.
pub fn inflate_gzip(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, InflateError> {
    read_bounded(MultiGzDecoder::new(input), max_bytes)
}

#[cfg(test)]
mod tests {
    use super::{Gz, InflateError, Level, deflate_raw, deflate_zlib, inflate_gzip, inflate_raw, inflate_raw_exact, inflate_zlib};
    use std::io::Write;

    #[test]
    fn raw_deflate_round_trips_and_enforces_exact_and_bounded_limits() -> Result<(), Box<dyn std::error::Error>> {
        let payload = b"boxcraft qcow2 cluster payload ".repeat(128);
        let compressed = deflate_raw(&payload, Level::Fast)?;

        assert_eq!(inflate_raw(&compressed, payload.len())?, payload);
        assert!(matches!(
            inflate_raw(&compressed, payload.len() - 1),
            Err(InflateError::LimitExceeded { limit }) if limit == payload.len() - 1
        ));

        let mut exact = vec![0u8; payload.len()];
        inflate_raw_exact(&compressed, &mut exact)?;
        assert_eq!(exact, payload);

        let mut too_small = vec![0u8; payload.len() - 1];
        assert!(matches!(
            inflate_raw_exact(&compressed, &mut too_small),
            Err(InflateError::LimitExceeded { limit }) if limit == payload.len() - 1
        ));

        let mut too_large = vec![0u8; payload.len() + 1];
        assert!(matches!(
            inflate_raw_exact(&compressed, &mut too_large),
            Err(InflateError::Truncated { expected }) if expected == payload.len() + 1
        ));

        assert!(matches!(inflate_raw(&[0xff, 0xff, 0xff], 1024), Err(InflateError::Io(_))));
        // Truncated raw deflate stream must fail instead of returning partial data.
        let truncated = &compressed[..compressed.len() / 2];
        assert!(matches!(inflate_raw(truncated, payload.len()), Err(InflateError::Io(_))));
        let mut exact_trunc = vec![0u8; 8];
        assert!(inflate_raw_exact(truncated, &mut exact_trunc).is_err());
        Ok(())
    }

    #[test]
    fn zlib_round_trips_and_enforces_limits() -> Result<(), Box<dyn std::error::Error>> {
        let payload = b"rfb extended clipboard payload ".repeat(64);
        let compressed = deflate_zlib(&payload, Level::Default)?;

        assert_eq!(inflate_zlib(&compressed, payload.len())?, payload);
        assert!(matches!(
            inflate_zlib(&compressed, payload.len() - 1),
            Err(InflateError::LimitExceeded { limit }) if limit == payload.len() - 1
        ));

        let empty = deflate_zlib(&[], Level::Best)?;
        assert!(inflate_zlib(&empty, 0)?.is_empty());
        assert!(matches!(inflate_zlib(&compressed, 0), Err(InflateError::LimitExceeded { limit: 0 })));

        assert!(matches!(inflate_zlib(b"corrupt", 1024), Err(InflateError::Io(_))));
        assert!(matches!(inflate_zlib(&compressed[..compressed.len() / 2], payload.len()), Err(InflateError::Io(_))));
        Ok(())
    }

    #[test]
    fn gzip_inflate_round_trips_and_enforces_limits() -> Result<(), Box<dyn std::error::Error>> {
        let payload = b"gzip bounded inflate test ".repeat(64);
        let mut compressed = Vec::new();
        {
            let mut gz = Gz::new(&mut compressed)?;
            gz.write_all(&payload)?;
            gz.finish()?;
        }

        assert_eq!(inflate_gzip(&compressed, payload.len())?, payload);
        assert!(matches!(
            inflate_gzip(&compressed, payload.len() - 1),
            Err(InflateError::LimitExceeded { limit }) if limit == payload.len() - 1
        ));
        assert!(matches!(inflate_gzip(b"not gzip", 1024), Err(InflateError::Io(_))));
        // RFC 1952 concatenated gzip members must all be decoded within the same limit.
        let mut concat = Vec::new();
        for part in [b"member-one:".as_slice(), b"member-two".as_slice()] {
            let mut gz = Gz::new(&mut concat)?;
            gz.write_all(part)?;
            gz.finish()?;
        }
        assert_eq!(inflate_gzip(&concat, 64)?, b"member-one:member-two");
        assert!(matches!(inflate_gzip(&concat, 15), Err(InflateError::LimitExceeded { limit: 15 })));
        Ok(())
    }
}
