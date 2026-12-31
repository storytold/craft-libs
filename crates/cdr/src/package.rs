//! The packages of versions 14 on (R25, R26): a ZIP archive holding the RIFF stream as
//! `content/riffData.cdr` (14 and 15), or as `content/root.dat` with its chunk bodies in the data
//! streams that `content/dataFileList.dat` names (16 on). A data stream is inflated only when a
//! chunk the reader reads, or a list it splits, points into it.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell};

use crate::input::Bytes;
use crate::limits::Budget;
use crate::riff::push;
use crate::zip::{self, Archive};
use crate::{Error, Warning};

const RIFF_DATA: &[u8] = b"content/riffData.cdr";
const ROOT: &[u8] = b"content/root.dat";
const DATA_FILE_LIST: &[u8] = b"content/dataFileList.dat";
const DATA_DIR: &[u8] = b"content/data/";

/// Is `bytes` a ZIP archive of at most `max_members` members with a `.cdr` drawing's root stream?
pub(crate) fn is_package(bytes: Bytes, max_members: usize) -> bool {
    zip::is_zip(&bytes.head(4)) && Archive::open(bytes, max_members).is_ok_and(|a| holds_drawing(&a))
}

/// Does the archive `zip` hold a `.cdr` drawing's root stream?
pub(crate) fn holds_drawing(zip: &Archive) -> bool {
    zip.find(RIFF_DATA).or_else(|| zip.find(ROOT)).is_some()
}

/// The RIFF stream of the package `bytes`, and its data streams when it has them (16 on).
pub(crate) fn open<'a>(bytes: impl Into<Bytes<'a>>, budget: &mut Budget) -> Result<(Cow<'a, [u8]>, Option<Streams<'a>>), Error> {
    let zip = Archive::open(bytes, budget.limits.members)?;
    if let Some(i) = zip.find(RIFF_DATA) {
        return Ok((member(&zip, i, budget)?, None));
    }
    let root = zip.find(ROOT).ok_or(Error::NotCdr)?;
    let root = member(&zip, root, budget)?;
    let list = match zip.find(DATA_FILE_LIST) {
        Some(i) => member(&zip, i, budget)?,
        None => Cow::Borrowed(&[][..]),
    };
    // One name for each line; a line feed after the last name ends it.
    let list = list.strip_suffix(b"\n").unwrap_or(&list);
    let mut members = Vec::new();
    if !list.is_empty() {
        for line in list.split(|&b| b == b'\n') {
            if members.len() == budget.limits.members {
                return Err(Error::Limit("package member count"));
            }
            let name = line.strip_suffix(b"\r").unwrap_or(line);
            let found = if name.len() <= usize::from(u16::MAX) - DATA_DIR.len() { zip.find(&[DATA_DIR, name].concat()) } else { None };
            // A data stream that is encrypted or packed some other way refuses the file, as the
            // root stream does.
            if let Some(i) = found {
                zip.check(i)?;
            }
            members.push(found);
        }
    }
    let loaded = (0..zip.count()).map(|_| Loaded::default()).collect();
    let streams = Streams { zip, members, loaded, member_limit: budget.limits.member, damaged: Cell::new(false) };
    Ok((root, Some(streams)))
}

/// Member `i` within the member limit and, when deflated, what is left to inflate.
fn member<'a>(zip: &Archive<'a>, i: usize, budget: &mut Budget) -> Result<Cow<'a, [u8]>, Error> {
    let m = zip.read(i, budget.limits.member, budget.inflate_left())?;
    budget.take_inflated(zip.inflate_cost(i))?;
    Ok(m)
}

/// What reading one package member gave.
#[derive(Debug)]
enum Slot<'a> {
    Read(Cow<'a, [u8]>),
    Damaged,
}

/// What a data stream is read for. Each has bytes of its own to inflate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reads {
    /// The drawing that every read returns.
    Drawing,
    /// What only a read of the blends needs.
    Blends,
}

/// One package member and what was asked of it.
#[derive(Debug, Default)]
struct Loaded<'a> {
    /// Its bytes, once read.
    slot: OnceCell<Slot<'a>>,
    /// Whether the drawing has paid for the bytes. It has not when only the blends read them.
    paid: Cell<bool>,
    /// Whether the member was past a limit when the drawing asked for it, and when the blends did.
    past_drawing: Cell<bool>,
    past_blends: Cell<bool>,
}

impl Loaded<'_> {
    fn past(&self, reads: Reads) -> &Cell<bool> {
        match reads {
            Reads::Drawing => &self.past_drawing,
            Reads::Blends => &self.past_blends,
        }
    }
}

/// The data streams of a version 16+ package, in `dataFileList.dat` order (R26).
#[derive(Debug)]
pub(crate) struct Streams<'a> {
    zip: Archive<'a>,
    /// The member holding each stream; `None` when the archive lacks it.
    members: Vec<Option<usize>>,
    /// Each member, so that streams naming one member read it once.
    loaded: Vec<Loaded<'a>>,
    member_limit: usize,
    /// A stream, or a chunk's bytes in one, could not be found.
    damaged: Cell<bool>,
}

impl<'a> Streams<'a> {
    /// The member holding stream `s`; `None` when there is no such stream.
    pub(crate) fn member_of(&self, s: usize) -> Option<usize> {
        *self.members.get(s)?
    }

    /// The size the archive gives stream `s`; `None` when there is no such stream.
    pub(crate) fn size(&self, s: usize) -> Option<usize> {
        Some(self.zip.size(self.member_of(s)?))
    }

    /// Stream `s`, its member read on first use within the member limit and, when deflated,
    /// within `left` more inflated bytes (which it takes from), those of `reads`. The drawing pays
    /// for a member that the blends read first, so it gets the same streams with them as without.
    pub(crate) fn get(&self, s: usize, reads: Reads, left: &Cell<usize>) -> Option<&[u8]> {
        let Some(i) = self.member_of(s) else {
            self.damaged.set(true);
            return None;
        };
        let member = self.loaded.get(i)?;
        let cost = self.zip.inflate_cost(i);
        let read = member.slot.get().is_some();
        // The blends read what is there for nothing.
        let free = read && (reads == Reads::Blends || member.paid.get());
        if !free && member.past(reads).get() {
            return None;
        }
        if !read {
            let slot = match self.zip.read(i, self.member_limit, left.get()) {
                Ok(b) => Slot::Read(b),
                Err(Error::Limit(_)) => {
                    member.past(reads).set(true);
                    return None;
                }
                Err(_) => {
                    self.damaged.set(true);
                    Slot::Damaged
                }
            };
            left.set(left.get().saturating_sub(cost));
            member.paid.set(reads == Reads::Drawing);
            member.slot.get_or_init(|| slot);
        } else if !free {
            let Some(rest) = left.get().checked_sub(cost) else {
                member.past(reads).set(true);
                return None;
            };
            left.set(rest);
            member.paid.set(true);
        }
        match member.slot.get()? {
            Slot::Read(b) => Some(b.as_ref()),
            Slot::Damaged => None,
        }
    }

    /// Was stream `s` left out for `reads` because it is past a limit? Chunks in it are then not
    /// damage.
    pub(crate) fn past_limit(&self, s: usize, reads: Reads) -> bool {
        self.member_of(s).and_then(|i| self.loaded.get(i)).is_some_and(|member| member.past(reads).get())
    }

    /// Mark a chunk whose stream bytes could not be found.
    pub(crate) fn note_damage(&self) {
        self.damaged.set(true);
    }

    /// The warnings for streams that were left out.
    pub(crate) fn warnings(&self, warn: &mut Vec<Warning>) {
        if self.damaged.get() {
            push(warn, Warning::Damaged);
        }
        if self.loaded.iter().any(|member| member.past_drawing.get() || member.past_blends.get()) {
            push(warn, Warning::TooDeep);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Limits;
    use crate::synth::{Member, zip};

    #[test]
    fn a_name_too_long_for_zip_keeps_its_stream_number() {
        let mut list = vec![b'a'; usize::from(u16::MAX) - DATA_DIR.len() + 1];
        list.extend_from_slice(b"\na.dat\n");
        let bytes = zip(
            &[
                Member { name: "content/root.dat".into(), data: vec![0; 4], deflate: false },
                Member { name: LIST.into(), data: list, deflate: false },
                Member { name: "content/data/a.dat".into(), data: vec![7], deflate: false },
            ],
            b"",
        );
        let (_, streams) = open(&bytes, &mut Budget::new(Limits::default())).unwrap();
        let streams = streams.unwrap();
        assert_eq!(streams.member_of(0), None);
        assert_eq!(streams.get(1, Reads::Drawing, &Cell::new(0)), Some(&[7][..]));
    }

    /// The drawing pays for a stream that the blends read first, once, and does without it when it
    /// could not have read the stream itself.
    #[test]
    fn a_stream_the_blends_read_costs_the_drawing_as_much_as_without_them() {
        let member = |name: &str, data: Vec<u8>, deflate| Member { name: name.into(), data, deflate };
        let bytes = zip(
            &[
                member("content/root.dat", vec![0; 4], false),
                member(LIST, b"a.dat\n".to_vec(), false),
                member("content/data/a.dat", vec![7; 100], true),
            ],
            b"",
        );
        let open = || open(&bytes, &mut Budget::new(Limits::default())).unwrap().1.unwrap();
        for (allowed, rest) in [(100, Some(0)), (99, None)] {
            let (streams, drawing, blends) = (open(), Cell::new(allowed), Cell::new(150));
            assert_eq!(streams.get(0, Reads::Blends, &blends), Some(&[7; 100][..]));
            assert_eq!((drawing.get(), blends.get()), (allowed, 50));
            for _ in 0..2 {
                assert_eq!(streams.get(0, Reads::Drawing, &drawing).is_some(), rest.is_some());
                assert_eq!((drawing.get(), blends.get()), (rest.unwrap_or(allowed), 50));
            }
            assert_eq!(streams.past_limit(0, Reads::Drawing), rest.is_none());
            assert!(!streams.past_limit(0, Reads::Blends));
        }
        // A stream past the bytes of the blends is still the drawing's to read, and then theirs.
        let (streams, drawing, blends) = (open(), Cell::new(100), Cell::new(99));
        assert_eq!(streams.get(0, Reads::Blends, &blends), None);
        assert!(streams.past_limit(0, Reads::Blends) && !streams.past_limit(0, Reads::Drawing));
        assert!(streams.get(0, Reads::Drawing, &drawing).is_some());
        assert!(streams.get(0, Reads::Blends, &blends).is_some());
        assert_eq!((drawing.get(), blends.get()), (0, 99));
        let mut warn = Vec::new();
        streams.warnings(&mut warn);
        assert_eq!(warn, [Warning::TooDeep]);
    }

    const LIST: &str = "content/dataFileList.dat";
}
