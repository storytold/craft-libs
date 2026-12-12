use std::io::{self, Seek, SeekFrom, Write};

/// The encoder's offsets begin at this image's header, even in a larger stream.
pub(super) struct ImageStream<W> {
    out: W,
    start: u64,
    position: u64,
    end: u64,
}

impl<W: Seek> ImageStream<W> {
    pub(super) fn new(mut out: W) -> io::Result<Self> {
        let start = out.stream_position()?;
        Ok(Self { out, start, position: 0, end: 0 })
    }
}

impl<W: Write> Write for ImageStream<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.out.write(bytes)?;
        self.position = self.position.checked_add(written as u64).ok_or(io::ErrorKind::InvalidInput)?;
        self.end = self.end.max(self.position);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

impl<W: Seek> Seek for ImageStream<W> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => self.end.checked_add_signed(offset),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        let absolute = self.start.checked_add(position).ok_or(io::ErrorKind::InvalidInput)?;
        self.out.seek(SeekFrom::Start(absolute))?;
        self.position = position;
        Ok(position)
    }
}
