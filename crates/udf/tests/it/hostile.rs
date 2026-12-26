//! Damaged images: the readers return an error or a listing, and never panic or hang.
//!
//! An image is mostly file data and zeros, so the sweep damages only the sectors that hold the file
//! systems: the seed is the first [`KEEP`] bytes of each of them, put back in place for each case.
//! Most damage would only break a descriptor's checksum or CRC, so both are recomputed after it,
//! and the damaged values reach the code that reads them.

use super::support::*;
use craft_testkit::hostile::{HammerConfig, hammer};
use craft_udf::{Data, Error, ReadLimits, Source, dvd};
use std::collections::{BTreeSet, HashMap};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;

/// The bytes of each structural sector that the sweep damages.
const KEEP: usize = 512;

/// Limits small enough that a damaged count cannot make a case slow.
const LIMITS: ReadLimits = ReadLimits { max_entries: 200, max_depth: 32, max_metadata_bytes: 64 << 10, max_extents: 2_000 };

/// An image with some sectors replaced and its length cut.
struct Overlay {
    base: Arc<Vec<u8>>,
    patched: HashMap<usize, Vec<u8>>,
    len: u64,
    pos: u64,
}

impl Read for Overlay {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let sector = (self.pos / SECTOR as u64) as usize;
        let within = (self.pos % SECTOR as u64) as usize;
        let source = self.patched.get(&sector).map_or_else(|| &self.base[sector * SECTOR..(sector + 1) * SECTOR], |s| s.as_slice());
        let n = buf.len().min(SECTOR - within).min((self.len - self.pos) as usize);
        buf[..n].copy_from_slice(&source[within..within + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Overlay {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(at) => at,
            SeekFrom::End(delta) => self.len.saturating_add_signed(delta),
            SeekFrom::Current(delta) => self.pos.saturating_add_signed(delta),
        };
        Ok(self.pos)
    }
}

/// The structural sectors of an image and where their descriptor tags are.
struct Seed {
    base: Arc<Vec<u8>>,
    /// (sector, offsets of the tags in it).
    slots: Vec<(usize, Vec<usize>)>,
}

impl Seed {
    fn new(image: Vec<u8>) -> Self {
        // Sectors of file data, from the listing.
        let mut data = BTreeSet::new();
        for entry in list_udf(&image).iter().filter(|e| !e.is_dir) {
            if let Data::Extents(extents) = &entry.data {
                for e in extents {
                    data.extend(e.sector as usize..e.sector as usize + (e.length as usize).div_ceil(SECTOR));
                }
            }
        }
        let slots = (0..image.len() / SECTOR)
            .filter(|s| !data.contains(s) && sector(&image, *s).iter().any(|b| *b != 0))
            .map(|s| (s, (0..SECTOR - 16).step_by(4).filter(|at| tag(sector(&image, s), *at).is_some_and(|(id, ..)| known_tag(id))).collect()))
            .collect();
        Seed { base: Arc::new(image), slots }
    }

    fn bytes(&self) -> Vec<u8> {
        self.slots.iter().flat_map(|(s, _)| sector(&self.base, *s)[..KEEP].to_vec()).collect()
    }

    /// The image with `damaged` in place of the seed: cut where `damaged` ends, tags recomputed.
    fn overlay(&self, damaged: &[u8]) -> Overlay {
        let mut patched = HashMap::new();
        let mut len = self.base.len() as u64;
        for (i, (s, tags)) in self.slots.iter().enumerate() {
            let chunk = damaged.get(i * KEEP..((i + 1) * KEEP).min(damaged.len())).unwrap_or_default();
            if chunk == &sector(&self.base, *s)[..KEEP] {
                continue;
            }
            let mut buf = sector(&self.base, *s).to_vec();
            buf[..chunk.len()].copy_from_slice(chunk);
            for at in tags {
                fix_tag(&mut buf, *at);
            }
            patched.insert(*s, buf);
            if chunk.len() < KEEP {
                len = (s * SECTOR + chunk.len()) as u64;
                break;
            }
        }
        Overlay { base: Arc::clone(&self.base), patched, len, pos: 0 }
    }
}

/// The descriptor tag identifiers of ECMA-167 3/7.2.1 and 4/7.2.1 (a run of zeros passes for a tag
/// of identifier 0).
fn known_tag(id: u16) -> bool {
    (1..=9).contains(&id) || (256..=266).contains(&id)
}

fn exercise(seed: &Seed, damaged: &[u8]) {
    let mut image = seed.overlay(damaged);
    let _ = craft_udf::list_udf_with(&mut image, &LIMITS);
    image.pos = 0;
    let _ = craft_udf::list_iso9660_with(&mut image, &LIMITS);
}

fn bridge_seed() -> Seed {
    let video =
        dvd::video_ts(vec![("VIDEO_TS.IFO".into(), Source::Bytes(pattern(4096, 1))), ("VTS_01_1.VOB".into(), Source::Bytes(pattern(5000, 2)))], &[]);
    let content = [file("Extras/\u{65e5}\u{672c}.txt", b"text"), file("Extras/Deeper/a.bin", &pattern(3000, 3)), file("README", b"read me")];
    Seed::new(bridge(Some(&video), &content).0)
}

fn udf250_seed() -> Seed {
    let files = [file("BDMV/index.bdmv", &pattern(300, 1)), file("BDMV/STREAM/00001.m2ts", &pattern(5000, 2)), file("\u{65e5}\u{672c}.txt", b"x")];
    Seed::new(udf250(&files, &["BDMV/AUXDATA"]).0)
}

/// About 50 000 cases, 9 s in a debug build; `CRAFT_HOSTILE_DIVISOR` runs a fraction of them.
#[test]
fn damaged_file_systems_never_panic_or_hang_a_listing() {
    for (label, seed) in [("bridge image", bridge_seed()), ("UDF 2.50 image", udf250_seed())] {
        let seed = Arc::new(seed);
        let bytes = seed.bytes();
        let shared = Arc::clone(&seed);
        hammer(&HammerConfig::new(label, 3_000), &bytes, move |damaged| exercise(&shared, damaged));
    }
}

#[test]
fn an_image_cut_at_any_sector_lists_or_fails_cleanly() {
    for seed in [bridge_seed(), udf250_seed()] {
        for sectors in 0..=seed.base.len() / SECTOR {
            let mut cut = Overlay { base: Arc::clone(&seed.base), patched: HashMap::new(), len: (sectors * SECTOR) as u64, pos: 0 };
            let _ = craft_udf::list_udf_with(&mut cut, &LIMITS);
            cut.pos = 0;
            let _ = craft_udf::list_iso9660_with(&mut cut, &LIMITS);
        }
    }
}

#[test]
fn a_directory_that_names_an_ancestor_is_not_walked_again() {
    let content = [file("Extras/a.txt", b"a"), file("Extras/Deeper/b.txt", b"b"), file("top.txt", b"t")];
    let (mut image, _) = bridge(None, &content);
    let start = le32(sector(&image, 34), 188) as usize;
    let root_fe = le32(sector(&image, start), 404);
    // Point Deeper's identifier in Extras back at the root.
    let extras = list_udf(&image).into_iter().find(|e| e.path == "Extras").unwrap();
    let at = extras.first_sector().unwrap() as usize * SECTOR;
    let stream = &mut image[at..at + extras.size as usize];
    let (offset, _, _) = fids(stream).into_iter().find(|(_, _, name)| name == b"\x08Deeper").unwrap();
    stream[offset + 24..offset + 28].copy_from_slice(&root_fe.to_le_bytes());
    fix_tag(stream, offset);
    let listed = list_udf(&image);
    assert_eq!(paths(&listed), ["Extras", "Extras/Deeper", "Extras/a.txt", "top.txt"]);
}

#[test]
fn the_limits_stop_a_listing_that_goes_deeper_or_reads_and_keeps_more_than_they_allow() {
    let deep = [file("1/2/3/4/5/deep.txt", b"x")];
    let (image, _) = bridge(None, &deep);
    let limits = |max_depth, max_metadata_bytes| ReadLimits { max_depth, max_metadata_bytes, ..ReadLimits::default() };
    let udf = |limits: &ReadLimits| craft_udf::list_udf_with(&mut Cursor::new(&image), limits);
    let iso = |limits: &ReadLimits| craft_udf::list_iso9660_with(&mut Cursor::new(&image), limits);
    // Five directories below the root.
    assert!(udf(&limits(5, u64::MAX)).is_ok() && iso(&limits(5, u64::MAX)).is_ok());
    assert!(matches!(udf(&limits(4, u64::MAX)), Err(Error::LimitExceeded(_))));
    assert!(matches!(iso(&limits(4, u64::MAX)), Err(Error::LimitExceeded(_))));
    // One budget for all six directories (the root's identifiers included) and every path listed.
    let start = le32(sector(&image, 34), 188) as usize;
    let root_fe = le32(sector(&image, start), 404) as usize;
    let root_size = u64::from(le32(sector(&image, start + root_fe), 56));
    let listed = list_udf(&image);
    let total = root_size + listed.iter().filter(|e| e.is_dir).map(|e| e.size).sum::<u64>() + listed.iter().map(|e| e.path.len() as u64).sum::<u64>();
    assert!(udf(&limits(255, total)).is_ok());
    assert!(matches!(udf(&limits(255, total - 1)), Err(Error::LimitExceeded(_))));
}
