//! The image as it is written: front to back, with the position kept, zeros for every gap, and the
//! sources copied in chunks.

use crate::{Error, SECTOR_SIZE, Source, WriteOptions, invalid_input};
use std::io::{Read, Write};

/// The size of the chunks a source is copied in.
const CHUNK: usize = 1 << 20;
/// Zeros, written in pieces of this size.
static ZEROS: [u8; 65536] = [0u8; 65536];

/// A writer that knows its position.
pub(crate) struct Sink<'a, W: Write> {
    out: &'a mut W,
    /// Bytes written so far.
    pos: u64,
    options: &'a WriteOptions,
}

/// The byte offset of `sector`.
pub(crate) fn sector_offset(sector: u32) -> u64 {
    u64::from(sector) * SECTOR_SIZE as u64
}

impl<'a, W: Write> Sink<'a, W> {
    pub(crate) fn new(out: &'a mut W, options: &'a WriteOptions) -> Self {
        Sink { out, pos: 0, options }
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.out.write_all(data).map_err(|error| Error::io("image", error))?;
        self.pos = self.pos.saturating_add(data.len() as u64);
        Ok(())
    }

    /// Writes `count` zero bytes.
    pub(crate) fn zeros(&mut self, count: u64) -> Result<(), Error> {
        let mut left = count;
        while left > 0 {
            let take = usize::try_from(left.min(ZEROS.len() as u64)).unwrap_or(ZEROS.len());
            self.write(ZEROS.get(..take).unwrap_or_default())?;
            left -= take as u64;
        }
        Ok(())
    }

    /// Writes zeros up to the start of `sector`. The layout never goes back, so a sector behind the
    /// position is a layout error.
    pub(crate) fn seek_sector(&mut self, sector: u32) -> Result<(), Error> {
        let target = sector_offset(sector);
        let gap = target.checked_sub(self.pos).ok_or_else(|| invalid_input("the layout went back over written sectors"))?;
        self.zeros(gap)
    }

    /// Writes `data` from the start of `sector`, padded with zeros to whole sectors.
    pub(crate) fn at_sector(&mut self, sector: u32, data: &[u8]) -> Result<(), Error> {
        self.seek_sector(sector)?;
        self.write(data)?;
        self.pad_to_sector()
    }

    /// Writes `data` here, padded with zeros to whole sectors.
    pub(crate) fn sectors(&mut self, data: &[u8]) -> Result<(), Error> {
        self.write(data)?;
        self.pad_to_sector()
    }

    /// Writes zeros up to the next sector boundary.
    pub(crate) fn pad_to_sector(&mut self) -> Result<(), Error> {
        let rest = self.pos % SECTOR_SIZE as u64;
        if rest == 0 { Ok(()) } else { self.zeros(SECTOR_SIZE as u64 - rest) }
    }

    /// Copies the `size` bytes of `source` here, in chunks, checking the cancel flag before each;
    /// then pads to whole sectors. A source with fewer or more bytes than `size` is an error.
    pub(crate) fn copy(&mut self, source: &Source, size: u64) -> Result<(), Error> {
        let name = source.describe();
        let mut reader = source.open()?;
        let mut buf = vec![0u8; CHUNK.min(usize::try_from(size).unwrap_or(CHUNK)).max(1)];
        let mut left = size;
        while left > 0 {
            if self.options.cancelled() {
                return Err(Error::Cancelled);
            }
            let want = usize::try_from(left.min(buf.len() as u64)).unwrap_or(buf.len());
            let chunk = buf.get_mut(..want).unwrap_or_default();
            let n = match reader.read(chunk) {
                Ok(n) => n,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Error::io(&name, error)),
            };
            if n == 0 {
                return Err(Error::SourceChanged(format!("{name} is shorter than it was")));
            }
            self.write(chunk.get(..n).unwrap_or_default())?;
            left -= n as u64;
        }
        let mut probe = [0u8; 1];
        if reader.read_exact(&mut probe).is_ok() {
            return Err(Error::SourceChanged(format!("{name} is longer than it was")));
        }
        self.pad_to_sector()
    }

    /// Flushes the writer.
    pub(crate) fn flush(&mut self) -> Result<(), Error> {
        self.out.flush().map_err(|error| Error::io("image", error))
    }

    /// The current sector; the position is always on a sector boundary between writes.
    pub(crate) fn sector(&self) -> u64 {
        self.pos / SECTOR_SIZE as u64
    }
}
