//! Image sequences (brands `msf1`, `hevc`: a burst of photos, ISO/IEC 23008-12, clause 7): the first
//! picture of a file that holds nothing else.
//!
//! Such a file has no `meta` box but a `moov` box with a track, as a video does (ISO/IEC 14496-12).
//! The track's first sync sample is a picture coded on its own. It is rewritten here as the only
//! item of a still image, with the properties its sample entry holds, so that everything after
//! this, limits included, is what a still image goes through. A sequence that also has a still
//! image (`meta`) opens as that image and never comes here.

use std::borrow::Cow;

use heic_rs::boxes::{BoxHeader, BoxIter};

use crate::Error;

/// Brands of the files with a track of HEVC pictures.
const BRANDS: [&[u8]; 3] = [b"msf1", b"hevc", b"hevx"];
/// Bytes of a visual sample entry before its boxes.
const VISUAL_ENTRY: usize = 78;

/// `bytes`, or a still image of the first picture when they are an image sequence without a still
/// image. A sequence it can't read that from comes back as it is, for the decoder to refuse.
pub(crate) fn as_still(bytes: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    let mut top = BoxIter::new(bytes);
    let brand = top.next().and_then(Result::ok).filter(|b| b.is(b"ftyp")).is_some_and(|b| {
        let (major, compatible) = (b.payload.get(..4), b.payload.get(8..).unwrap_or_default().as_chunks::<4>().0);
        major.into_iter().chain(compatible.iter().map(<[u8; 4]>::as_slice)).any(|b| BRANDS.contains(&b))
    });
    if !brand {
        return Ok(Cow::Borrowed(bytes));
    }
    let mut movie = None;
    for b in top {
        // A damaged file may have a `meta` box past the damage: the decoder says what is wrong.
        let Ok(b) = b else { return Ok(Cow::Borrowed(bytes)) };
        if b.is(b"meta") {
            return Ok(Cow::Borrowed(bytes));
        }
        if b.is(b"moov") {
            movie.get_or_insert(b);
        }
    }
    let Some(movie) = movie else { return Ok(Cow::Borrowed(bytes)) };
    // `pict` is the handler of an image sequence; some writers leave the video one.
    let track = [b"pict", b"vide"].into_iter().find_map(|kind| children(&movie).filter(|b| b.is(b"trak")).find_map(|b| Track::read(&b, kind)));
    match track {
        Some(track) => track.still(bytes).map(Cow::Owned),
        None => Ok(Cow::Borrowed(bytes)),
    }
}

/// The boxes in `b`, up to the first damaged one.
fn children<'a>(b: &BoxHeader<'a>) -> impl Iterator<Item = BoxHeader<'a>> + use<'a> {
    b.children().map_while(Result::ok)
}

fn child<'a>(b: &BoxHeader<'a>, kind: &[u8; 4]) -> Option<BoxHeader<'a>> {
    children(b).find(|c| c.is(kind))
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..)?.first_chunk().map(|b| u16::from_be_bytes(*b))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..)?.first_chunk().map(|b| u32::from_be_bytes(*b))
}

/// The `n`th entry, of `len` bytes, of a table that starts at `from`, right after the number of its
/// entries. What a damaged table holds past that number is none of them.
fn entry(table: &[u8], from: usize, len: usize, n: usize) -> Option<&[u8]> {
    if n >= be32(table, from.checked_sub(4)?)? as usize {
        return None;
    }
    let at = n.checked_mul(len)?.checked_add(from)?;
    table.get(at..at.checked_add(len)?)
}

/// The boxes that a table of them (`stsd`, `dref`) declares, up to the first damaged one.
fn table_boxes(table: &[u8]) -> impl Iterator<Item = BoxHeader<'_>> {
    let declared = be32(table, 4).unwrap_or(0) as usize;
    BoxIter::new(table.get(8..).unwrap_or_default()).map_while(Result::ok).take(declared)
}

fn is_hevc(entry: &BoxHeader<'_>) -> bool {
    entry.is(b"hvc1") || entry.is(b"hev1")
}

/// A track of HEVC pictures.
struct Track<'a> {
    /// Quarter turns counter-clockwise, as `irot` has them, from the track's matrix.
    turns: u8,
    samples: BoxHeader<'a>,
    /// `stsd`, the sample entries.
    entries: &'a [u8],
    /// `dref`, where the data of the samples is, if the track says.
    places: Option<&'a [u8]>,
}

impl<'a> Track<'a> {
    /// The track in a `trak` box when its handler is `kind` and its pictures are HEVC.
    fn read(track: &BoxHeader<'a>, kind: &[u8; 4]) -> Option<Track<'a>> {
        let media = child(track, b"mdia")?;
        // version and flags, 4 bytes set to 0, the handler
        if child(&media, b"hdlr")?.payload.get(8..12)? != kind {
            return None;
        }
        let info = child(&media, b"minf")?;
        let samples = child(&info, b"stbl")?;
        let places = child(&info, b"dinf").and_then(|b| child(&b, b"dref")).map(|b| b.payload);
        let entries = child(&samples, b"stsd")?.payload;
        table_boxes(entries).any(|e| is_hevc(&e)).then_some(())?;
        Some(Track { turns: child(track, b"tkhd").map_or(0, |b| quarter_turns(b.payload)), samples, entries, places })
    }

    fn table(&self, kind: &[u8; 4]) -> &'a [u8] {
        child(&self.samples, kind).map_or(&[], |b| b.payload)
    }

    /// Where in the file the first sync sample is, and which sample entry (from 0) describes it.
    fn first_picture(&self) -> Option<(u64, u32, usize)> {
        // Without `stss` every sample is a sync sample; an empty one says that none is.
        let sample = match child(&self.samples, b"stss") {
            Some(sync) if be32(sync.payload, 4)? == 0 => return None,
            Some(sync) => be32(sync.payload, 8)?.checked_sub(1)? as usize,
            // A damaged box among the tables may hide it.
            None if self.samples.children().any(|b| b.is_err()) => return None,
            None => 0,
        };
        let sizes = self.table(b"stsz");
        let count = be32(sizes, 8)? as usize;
        let size = |n: usize| match be32(sizes, 4)? {
            0 => be32(entry(sizes, 12, 4, n)?, 0),
            same => Some(same),
        };
        if sample >= count {
            return None;
        }
        // `stsc`: runs of chunks with the same number of samples (first chunk, samples, entry).
        let runs = self.table(b"stsc");
        let declared = be32(runs, 4)? as usize;
        let run = |n: usize| Some([0, 4, 8].map(|at| entry(runs, 8, 12, n).and_then(|e| be32(e, at)))).filter(|r| r[0].is_some());
        let mut before = 0_usize;
        let mut n = 0;
        let (chunk, description) = loop {
            let [Some(first), Some(per_chunk @ 1..), Some(description)] = run(n)? else { return None };
            let within = sample.checked_sub(before)?;
            let chunk = (first.checked_sub(1)? as usize).checked_add(within / per_chunk as usize)?;
            match run(n + 1).and_then(|r| r[0]) {
                Some(next) if chunk >= (next as usize).saturating_sub(1) => {
                    before = before.checked_add((next.checked_sub(first)? as usize).checked_mul(per_chunk as usize)?)?;
                    n += 1;
                }
                // A run that the table declares and does not hold.
                None if n + 1 < declared => return None,
                _ => {
                    before = sample - within % per_chunk as usize;
                    break (chunk, description.checked_sub(1)? as usize);
                }
            }
        };
        // A file has one of the two; `stco` counts when it has both.
        let start = match child(&self.samples, b"stco") {
            Some(offsets) => u64::from(be32(entry(offsets.payload, 8, 4, chunk)?, 0)?),
            None => u64::from_be_bytes(*entry(self.table(b"co64"), 8, 8, chunk)?.first_chunk()?),
        };
        // The samples before it in its chunk. Their sizes are in the file unless they are all the same.
        let skipped = match be32(sizes, 4)? {
            0 => (before..sample).try_fold(0_u64, |sum, n| sum.checked_add(u64::from(size(n)?)))?,
            same => u64::from(same).checked_mul((sample - before) as u64)?,
        };
        let start = start.checked_add(skipped)?;
        Some((start, size(sample)?, description))
    }

    /// Whether the samples of `entry` are in the file itself: the flag of the data reference it names
    /// (ISO/IEC 14496-12, 8.7.2). A track without data references says nothing else.
    fn in_this_file(&self, entry: &BoxHeader<'_>) -> bool {
        let Some(places) = self.places else { return true };
        let named = be16(entry.payload, 6).and_then(|n| usize::from(n).checked_sub(1));
        let place = named.and_then(|n| table_boxes(places).nth(n));
        place.and_then(|b| be32(b.payload, 0)).is_some_and(|flags| flags & 1 != 0)
    }

    /// A still image of the first picture of the track in `file`.
    fn still(&self, file: &[u8]) -> Result<Vec<u8>, Error> {
        let bad = || Error::Malformed("the first picture of the image sequence can't be found".into());
        let (start, len, description) = self.first_picture().ok_or_else(bad)?;
        let start = usize::try_from(start).map_err(|_| bad())?;
        let data = file.get(start..start.checked_add(len as usize).ok_or_else(bad)?).ok_or_else(bad)?;
        let sample_entry = table_boxes(self.entries).nth(description).filter(is_hevc).ok_or_else(bad)?;
        if !self.in_this_file(&sample_entry) {
            return Err(Error::Unsupported("an image sequence whose pictures are in another file"));
        }
        let (width, height) = be16(sample_entry.payload, 24).zip(be16(sample_entry.payload, 26)).ok_or_else(bad)?;
        let boxes = || BoxIter::new(sample_entry.payload.get(VISUAL_ENTRY..).unwrap_or_default()).map_while(Result::ok);

        // The properties, in the order they apply; what the decoder must understand is essential.
        let mut props = full_box(b"ispe", &[u32::from(width).to_be_bytes(), u32::from(height).to_be_bytes()].concat());
        let mut associated = vec![1_u8];
        let mut add = |b: Vec<u8>, essential: u8| {
            props.extend(b);
            associated.push((associated.len() as u8 + 1) | essential);
        };
        let config = boxes().find(|b| b.is(b"hvcC")).ok_or_else(bad)?;
        add(plain_box(b"hvcC", config.payload), 0x80);
        for kind in [b"nclx", b"prof", b"rICC"] {
            if let Some(b) = boxes().find(|b| b.is(b"colr") && b.payload.starts_with(kind)) {
                add(plain_box(b"colr", b.payload), 0);
            }
        }
        if let Some(b) = boxes().find(|b| b.is(b"clap")) {
            add(plain_box(b"clap", b.payload), 0x80);
        }
        if self.turns != 0 {
            add(plain_box(b"irot", &[self.turns]), 0x80);
        }

        const ITEM: [u8; 2] = [0, 1];
        let handler = full_box(b"hdlr", b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0");
        let primary = full_box(b"pitm", &ITEM);
        let entry = plain_box(b"infe", &[&[2, 0, 0, 0][..], &ITEM, &[0, 0], b"hvc1\0"].concat());
        let items = full_box(b"iinf", &[&ITEM[..], &entry].concat());
        let association = full_box(b"ipma", &[&[0, 0, 0, 1][..], &ITEM, &[associated.len() as u8], &associated].concat());
        let properties = plain_box(b"iprp", &[plain_box(b"ipco", &props), association].concat());
        let ftyp = plain_box(b"ftyp", b"heic\0\0\0\0mif1heic");
        let head = |at: u32| {
            // 32-bit offsets and lengths, no base; one item of one extent
            let place = full_box(b"iloc", &[&[0x44, 0, 0, 1][..], &ITEM, &[0, 0, 0, 1], &at.to_be_bytes(), &len.to_be_bytes()].concat());
            let meta = full_box(b"meta", &[&handler[..], &primary, &place, &items, &properties].concat());
            [&ftyp[..], &meta].concat()
        };
        let mut still = head(0);
        still = head(u32::try_from(still.len() + 8).map_err(|_| bad())?);
        still.extend(plain_box(b"mdat", data));
        Ok(still)
    }
}

/// The turn a track's matrix makes. A matrix is the nine values a b u, c d v, x y w; a point is at
/// (a x + c y, b x + d y) after it, y downwards. Anything but a quarter turn is left out.
fn quarter_turns(tkhd: &[u8]) -> u8 {
    let at = if tkhd.first() == Some(&1) { 52 } else { 40 };
    let sign = |n: usize| be32(tkhd, at + 4 * n).map(|v| (v as i32).signum());
    match [0, 1, 3, 4].map(sign) {
        [Some(0), Some(-1), Some(1), Some(0)] => 1,
        [Some(-1), Some(0), Some(0), Some(-1)] => 2,
        [Some(0), Some(1), Some(-1), Some(0)] => 3,
        _ => 0,
    }
}

fn plain_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    // The payloads are pieces of one file whose own boxes had 32-bit sizes, or samples of such a size.
    let size = u32::try_from(payload.len().saturating_add(8)).unwrap_or(u32::MAX);
    [&size.to_be_bytes()[..], kind, payload].concat()
}

/// A box of version 0 without flags.
fn full_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    plain_box(kind, &[&[0; 4], payload].concat())
}
