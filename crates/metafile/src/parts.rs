//! Metafiles read from a source in parts: a file on disk does not have to be held in memory whole.
//!
//! The readers take their records from an [`Input`], which is a slice or a [`Window`] over a source.
//! Both answer the same calls, so a file gives the same picture either way.

use std::borrow::Cow;
use std::io::{self, Read, Seek, SeekFrom};

use crate::bytes::Bytes;
use crate::cgm::{Cgm, CgmError};
use crate::pict::Blended;
use crate::{Error, Kind, Limits, Picture, UnitFacts};

/// Fewest bytes read from a source at a time, while it has them, and the size of [`Input::head`].
pub(crate) const WINDOW: usize = 64 << 10;

/// A file as the readers take it.
pub(crate) struct Input<'a> {
    /// All of a file in memory; the first [`WINDOW`] bytes of a source.
    pub head: &'a [u8],
    pub body: Body<'a>,
}

impl<'a> Input<'a> {
    pub fn memory(bytes: &'a [u8]) -> Self {
        Self { head: bytes, body: Body::Memory(bytes) }
    }
}

/// The bytes of a file by their offset. Every read is `None` past the end, and after a source failed.
pub(crate) enum Body<'a> {
    Memory(&'a [u8]),
    Parts(&'a mut (dyn Parts + 'a)),
}

/// A source read in parts ([`Window`], whatever it reads from).
pub(crate) trait Parts {
    fn len(&self) -> usize;
    fn get(&mut self, off: usize, len: usize) -> Option<&[u8]>;
}

impl<'a> Body<'a> {
    pub fn len(&self) -> usize {
        match self {
            Self::Memory(bytes) => bytes.len(),
            Self::Parts(parts) => parts.len(),
        }
    }

    pub fn slice(&mut self, off: usize, len: usize) -> Option<&[u8]> {
        match self {
            Self::Memory(bytes) => Bytes(bytes).slice(off, len),
            Self::Parts(parts) => parts.get(off, len),
        }
    }

    /// [`Self::slice`] for a caller that keeps the bytes while it reads on: a source's are copied.
    pub fn kept(&mut self, off: usize, len: usize) -> Option<Cow<'a, [u8]>> {
        match self {
            Self::Memory(bytes) => Bytes(bytes).slice(off, len).map(Cow::Borrowed),
            Self::Parts(parts) => parts.get(off, len).map(|b| Cow::Owned(b.to_vec())),
        }
    }

    pub fn u16(&mut self, off: usize) -> Option<u16> {
        Bytes(self.slice(off, 2)?).u16(0)
    }

    pub fn i16(&mut self, off: usize) -> Option<i16> {
        Bytes(self.slice(off, 2)?).i16(0)
    }

    pub fn u32(&mut self, off: usize) -> Option<u32> {
        Bytes(self.slice(off, 4)?).u32(0)
    }
}

/// The part of a source that was read last.
struct Window<R> {
    source: R,
    len: usize,
    /// Where `held` is in the source.
    at: usize,
    held: Vec<u8>,
    /// The end of the furthest bytes the source gave.
    reached: usize,
    /// What stopped the reading. Nothing is read after it.
    error: Option<io::Error>,
}

impl<R: Read + Seek> Window<R> {
    fn fill(&mut self, off: usize, len: usize) -> io::Result<()> {
        let want = len.max(WINDOW).min(self.len.saturating_sub(off));
        self.held.clear();
        if want <= WINDOW && self.held.capacity() > WINDOW {
            // The room of a large record is not kept for the small ones after it.
            self.held = Vec::new();
        }
        self.held.try_reserve_exact(want).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        self.held.resize(want, 0);
        self.source.seek(SeekFrom::Start(off as u64))?;
        self.source.read_exact(&mut self.held)?;
        self.at = off;
        self.reached = self.reached.max(off + want);
        Ok(())
    }

    /// Reads the last byte of a source that was not read to its end. A record passed over is only
    /// compared with the length the source states, so this finds one whose bytes are missing.
    fn check_end(&mut self) -> io::Result<()> {
        if self.reached < self.len {
            self.source.seek(SeekFrom::Start(self.len as u64 - 1))?;
            self.source.read_exact(&mut [0])?;
            self.reached = self.len;
        }
        Ok(())
    }
}

impl<R: Read + Seek> Parts for Window<R> {
    fn len(&self) -> usize {
        self.len
    }

    fn get(&mut self, off: usize, len: usize) -> Option<&[u8]> {
        let end = off.checked_add(len).filter(|end| *end <= self.len && self.error.is_none())?;
        let held = off >= self.at && end <= self.at.saturating_add(self.held.len());
        if !held && let Err(error) = self.fill(off, len) {
            self.held.clear();
            self.error = Some(error);
            return None;
        }
        self.held.get(off.checked_sub(self.at)?..end.checked_sub(self.at)?)
    }
}

/// Reads a metafile from a source that can seek, such as a file on disk, one record at a time.
///
/// Each method reads the file from its start and gives what the function of its name gives for the
/// same bytes. The outer error is that of a read that failed, which gives no picture: the source's
/// own error, [`io::ErrorKind::UnexpectedEof`] when the source ends before its length, also in a
/// part that is passed over, or [`io::ErrorKind::OutOfMemory`] when there is no room for a record or
/// the check of [`Limits::with_room`] refuses memory for the picture. If the check refuses memory,
/// the reader returns that error without reading or checking the rest of the source.
///
/// A caller can stop a read by returning an error from the source. After
/// [`io::ErrorKind::Interrupted`], the reader calls [`Read::read`] again.
///
/// The length and the bytes of the source must stay the same while the reader is in use. After a
/// change, make a new reader.
///
/// Of the file, the reader holds the first 64 KiB, and the largest record or 64 KiB, whichever is
/// more. Comments that draw nothing are passed over. A QuickDraw picture's packed rows and a CGM's
/// partitions are read one by one. An EMF inside a WMF and the parameters of one CGM element are
/// put together in memory, up to the limits the slice functions have.
///
/// A reader made with [`PartReader::with_limits`] parses as the methods of [`Limits`] do.
pub struct PartReader<R> {
    head: Vec<u8>,
    window: Window<R>,
    limits: Limits,
}

impl<R: Read + Seek> PartReader<R> {
    /// A reader of all of `source`, which it reads from offset 0. A source longer than `usize::MAX`
    /// is an error of the kind [`io::ErrorKind::FileTooLarge`].
    pub fn new(mut source: R) -> io::Result<Self> {
        let len = usize::try_from(source.seek(SeekFrom::End(0))?).map_err(|_| io::Error::from(io::ErrorKind::FileTooLarge))?;
        let mut window = Window { source, len, at: 0, held: Vec::new(), reached: 0, error: None };
        window.fill(0, 0)?;
        Ok(Self { head: window.held.clone(), window, limits: Limits::default() })
    }

    /// The same reader with `limits` for the files it parses.
    pub fn with_limits(self, limits: Limits) -> Self {
        Self { limits, ..self }
    }

    /// [`crate::sniff`], from the first 64 KiB.
    pub fn sniff(&self) -> Option<Kind> {
        crate::sniff(&self.head)
    }

    /// [`crate::parse`].
    pub fn parse(&mut self) -> io::Result<Result<Picture, Error>> {
        let limits = self.limits;
        self.read(|input| crate::parse_input(input, limits))
    }

    /// [`crate::parse_blended`].
    pub fn parse_blended(&mut self) -> io::Result<Result<Blended, Error>> {
        let limits = self.limits;
        self.read(|input| crate::parse_blended_input(input, limits))
    }

    /// [`crate::unit_facts`].
    pub fn unit_facts(&mut self) -> io::Result<Option<UnitFacts>> {
        self.read(|input| Ok(crate::units::facts(input)))
    }

    /// [`crate::ends_early`].
    pub fn ends_early(&mut self, kind: Kind) -> io::Result<bool> {
        self.read(|input| Ok(crate::eof::stops_early(input, kind)))
    }

    /// [`crate::parse_pict`].
    pub fn parse_pict(&mut self) -> io::Result<Result<Picture, Error>> {
        let limits = self.limits;
        self.read(|input| crate::pict::parse_input(input, limits))
    }

    /// [`crate::parse_pict_blended`].
    pub fn parse_pict_blended(&mut self) -> io::Result<Result<Blended, Error>> {
        let limits = self.limits;
        self.read(|input| crate::pict::parse_blended_input(input, limits))
    }

    /// [`crate::parse_cgm`].
    pub fn parse_cgm(&mut self, abstract_side: f64) -> io::Result<Result<Cgm, CgmError>> {
        let limits = self.limits;
        self.read(|input| crate::cgm::parse_input(input, abstract_side, limits))
    }

    fn read<T>(&mut self, read: impl FnOnce(Input<'_>) -> io::Result<T>) -> io::Result<T> {
        if self.window.error.is_none() {
            let out = read(Input { head: &self.head, body: Body::Parts(&mut self.window) });
            if self.window.error.is_none() {
                let out = out?;
                return self.window.check_end().map(|()| out);
            }
        }
        // What was read before the failure is not the file. The next call tries again.
        Err(self.window.error.take().unwrap_or_else(|| io::ErrorKind::Other.into()))
    }
}
