//! The limits that hold for a whole file, scaled by the chunks its caller counts in it, and the
//! check for memory past the first chunk's. The limits of one record or image do not scale.

use std::cell::Cell;
use std::io;
use std::num::NonZeroUsize;

use crate::cgm::{self, Cgm, CgmError};
use crate::parts::Input;
use crate::pict::{self, Blended};
use crate::{Error, MAX_BYTES, Picture, budget, dib};

/// Bytes asked for with each further [`MAX_BYTES`] a picture holds, with as much again for temporary
/// copies such as a decoded image beside its cropped copy or a mask beside its source.
const SHARE: u64 = 2 * MAX_BYTES as u64;

/// How much one file may ask of the reader.
///
/// The limits on a whole file (its items, the bytes and the work they take, its records and the
/// pixels of its images, see the README) hold for one chunk of the file. A caller that takes a file
/// as several chunks gives their number, and the file may ask for that many times as much. This
/// also scales the operations in one EMF path bracket. The limits on the points in one record
/// and the pixels in one image stay fixed. [`crate::parse`] and the other functions use one chunk.
///
/// The outer error of each method has the kind [`io::ErrorKind::OutOfMemory`]. It is given only when
/// the check of [`Limits::with_room`] refuses memory.
///
/// ```
/// use std::num::NonZeroUsize;
///
/// let bytes = b"not a metafile";
/// let chunks = NonZeroUsize::new(bytes.len().div_ceil(4 << 20)).unwrap_or(NonZeroUsize::MIN);
/// let limits = craft_metafile::Limits::for_chunks(chunks).with_room(|bytes| bytes < (8 << 30));
/// assert_eq!(limits.parse(bytes).unwrap(), Err(craft_metafile::Error::NotMetafile));
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    chunks: NonZeroUsize,
    room: Option<fn(u64) -> bool>,
}

impl Default for Limits {
    /// The limits of one chunk.
    fn default() -> Self {
        Self::for_chunks(NonZeroUsize::MIN)
    }
}

impl Limits {
    /// The limits of a file of `chunks` chunks. The memory a picture may take grows with them.
    /// [`Limits::with_room`] is optional. Without it, the reader does not check for available memory.
    pub const fn for_chunks(chunks: NonZeroUsize) -> Self {
        Self { chunks, room: None }
    }

    /// Asks `room` whether so many more bytes of memory can be taken, each time the picture grows
    /// past another 256 MiB, an image about to be decoded included. When it answers false the parse
    /// stops with an error of the kind
    /// [`io::ErrorKind::OutOfMemory`]. A picture within the first 256 MiB does not ask. A WMF that
    /// draws something itself gives that drawing when memory for the EMF it carries is refused.
    pub const fn with_room(self, room: fn(u64) -> bool) -> Self {
        Self { room: Some(room), ..self }
    }

    /// Parses a WMF, EMF, or QuickDraw picture within these limits. For the blends its items need,
    /// use [`Limits::parse_blended`].
    pub fn parse(self, bytes: &[u8]) -> io::Result<Result<Picture, Error>> {
        crate::parse_input(Input::memory(bytes), self)
    }

    /// [`crate::parse_blended`] within these limits.
    pub fn parse_blended(self, bytes: &[u8]) -> io::Result<Result<Blended, Error>> {
        crate::parse_blended_input(Input::memory(bytes), self)
    }

    /// [`crate::parse_pict`] within these limits.
    pub fn parse_pict(self, bytes: &[u8]) -> io::Result<Result<Picture, Error>> {
        pict::parse_input(Input::memory(bytes), self)
    }

    /// [`crate::parse_pict_blended`] within these limits.
    pub fn parse_pict_blended(self, bytes: &[u8]) -> io::Result<Result<Blended, Error>> {
        pict::parse_blended_input(Input::memory(bytes), self)
    }

    /// [`crate::parse_cgm`] within these limits.
    pub fn parse_cgm(self, bytes: &[u8], abstract_side: f64) -> io::Result<Result<Cgm, CgmError>> {
        cgm::parse_input(Input::memory(bytes), abstract_side, self)
    }

    /// Reads one file with `read` under these limits and fresh budgets. Those of a file being read on
    /// this thread, whose source or memory check reads this one, are put back afterward, also when
    /// `read` panics.
    pub(crate) fn run<T>(self, read: impl FnOnce() -> T) -> io::Result<T> {
        let _outer = Outer { file: FILE.replace(File::new(self)), steps: budget::left(), pixels: dib::decode_left() };
        budget::start(total(budget::MAX_WORK));
        dib::set_decode_budget(total(dib::MAX_DECODE_PIXELS));
        let out = read();
        if refused() { Err(io::ErrorKind::OutOfMemory.into()) } else { Ok(out) }
    }
}

/// The state of the file whose source or memory check reads another one, put back on drop.
struct Outer {
    file: File,
    steps: u64,
    pixels: u64,
}

impl Drop for Outer {
    fn drop(&mut self) {
        FILE.set(self.file);
        budget::start(self.steps);
        dib::set_decode_budget(self.pixels);
    }
}

/// What a file may take and has taken, the metafiles nested in it included.
#[derive(Clone, Copy)]
struct File {
    limits: Limits,
    /// The memory the caller gave, in shares of [`MAX_BYTES`] past the first.
    shares: usize,
    /// Whether the caller refused memory.
    refused: bool,
    /// The bytes held by the picture being read, and by the pictures it is nested in.
    held: usize,
    outside: usize,
}

impl File {
    const fn new(limits: Limits) -> Self {
        Self { limits, shares: 0, refused: false, held: 0, outside: 0 }
    }
}

thread_local! {
    /// The file being parsed on this thread.
    static FILE: Cell<File> = const { Cell::new(File::new(Limits::for_chunks(NonZeroUsize::MIN))) };
}

/// The most the file being parsed may take of something of which one chunk may take `limit`.
pub(crate) fn total(limit: u64) -> u64 {
    limit.saturating_mul(FILE.get().limits.chunks.get() as u64)
}

/// [`total`] for a count. It stays below `usize::MAX`, so a sum that saturates there is over every
/// limit, and one within the limit does not overflow. 16 chunks of [`MAX_BYTES`] reach that on a
/// 32-bit target.
pub(crate) fn count(limit: usize) -> usize {
    limit.saturating_mul(FILE.get().limits.chunks.get()).min(usize::MAX - 1)
}

/// How many items `list` has room for once it holds `more` of them. A list without room for them
/// moves to a buffer of twice the size, or of the size they need. The old buffer is a temporary copy,
/// for which each share the caller gives has room.
pub(crate) fn grown<T>(list: &Vec<T>, more: usize) -> usize {
    /// The items of the smallest buffer of a list that is filled one by one.
    const FIRST: usize = 4;
    let (needed, room) = (list.len().saturating_add(more), list.capacity());
    if needed <= room { room } else { needed.max(room.saturating_mul(2)).max(FIRST) }
}

/// The bytes `list` takes more once it holds `more` items more.
pub(crate) fn growth<T>(list: &Vec<T>, more: usize) -> usize {
    bytes_of::<T>(grown(list, more).saturating_sub(list.capacity()))
}

/// The bytes that `count` items take.
pub(crate) const fn bytes_of<T>(count: usize) -> usize {
    count.saturating_mul(std::mem::size_of::<T>())
}

/// Whether the caller refused memory for the file being parsed, which then gives no picture.
pub(crate) fn refused() -> bool {
    FILE.get().refused
}

/// Whether the picture being read may hold `bytes`. Asks the caller when that and what the pictures
/// around it hold are past what it gave. Once it refused, the answer stays false for the file.
pub(crate) fn may_hold(bytes: usize) -> bool {
    let mut file = FILE.get();
    file.held = bytes;
    let shares = file.outside.saturating_add(bytes).saturating_sub(1) / MAX_BYTES;
    if shares > file.shares && !file.refused {
        let more = ((shares - file.shares) as u64).saturating_mul(SHARE);
        file.refused = file.limits.room.is_some_and(|room| !room(more));
        if !file.refused {
            file.shares = shares;
        }
    }
    FILE.set(file);
    !file.refused
}

/// [`may_hold`] for `bytes` beside what the picture holds, asked before an image is decoded.
pub(crate) fn may_add(bytes: usize) -> bool {
    let held = FILE.get().held;
    let fits = may_hold(held.saturating_add(bytes));
    FILE.set(File { held, ..FILE.get() });
    fits
}

/// Reads a picture inside the one being read, whose bytes stay held meanwhile.
pub(crate) fn nested<T>(read: impl FnOnce() -> T) -> T {
    let outer = FILE.get();
    FILE.set(File { held: 0, outside: outer.outside.saturating_add(outer.held), ..outer });
    let out = read();
    FILE.set(File { held: outer.held, outside: outer.outside, ..FILE.get() });
    out
}

/// [`nested`] for a picture the file can do without: memory refused for it is not refused for the
/// file, and memory given for it stays given.
pub(crate) fn optional<T>(read: impl FnOnce() -> T) -> T {
    let refused = refused();
    let out = nested(read);
    FILE.set(File { refused, ..FILE.get() });
    out
}
