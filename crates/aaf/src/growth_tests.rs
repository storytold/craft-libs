//! The value bytes a reader goes through grow in step with the number of references in the file. The
//! tests count bytes and never measure time.
//!
//! In test builds these places report to [`count`]: each read of a Bento reference list, value or start
//! of a value, each AAF stream, text value, weak reference path and list of marker components, and each
//! list of source markers that the AAF writer goes through. Scans of objects already in memory are not
//! counted, but [`pass_property`] counts the properties that a lookup in an OMF or AAF object compares, and
//! [`compare_key`] the keys that the writers compare to put sources together. A case builds one shape of
//! file with [`N`], `2 * N` and `4 * N` references. The second step adds twice as many references as the
//! first, so it adds about twice as many bytes. A reader that reads a whole list again for each of its entries adds
//! about four times as many, and the case fails.

use std::cell::Cell;

use craft_timeline::{FrameRate, Tick};

use crate::model::{CItem, CKind, CMarker, Document};
use crate::omf::bento::Writer;
use crate::testdoc::{IDENTITY, channels_of_files, clip, composition, sound_only, source, track};
use crate::{Report, aaf, omf};

/// References in the smallest file of each case.
const N: usize = 64;

thread_local! {
    static COUNTED: Cell<usize> = const { Cell::new(0) };
    static PASSED: Cell<usize> = const { Cell::new(0) };
    static KEYS: Cell<usize> = const { Cell::new(0) };
}

/// Adds one to the keys this thread's writers compared.
pub(crate) fn compare_key() {
    KEYS.set(KEYS.get().saturating_add(1));
}

/// The keys that a writer compared in `run`. Each source whose key came before takes at least one
/// comparison, `repeats` in all; fewer mean that the writer searches in a way that is not counted.
pub(crate) fn keys_compared(repeats: usize, run: impl FnOnce()) -> usize {
    KEYS.set(0);
    run();
    let compared = KEYS.get();
    assert!(compared >= repeats, "{compared} keys compared for {repeats} repeated ones");
    compared
}

/// Adds one to the properties this thread's lookups in OMF and AAF objects compared.
pub(crate) fn pass_property() {
    PASSED.set(PASSED.get().saturating_add(1));
}

/// The properties that lookups compared in `run`.
pub(crate) fn passed(run: impl FnOnce()) -> usize {
    PASSED.set(0);
    run();
    PASSED.get()
}

/// The bytes counted in `run`.
pub(crate) fn counted(run: impl FnOnce()) -> usize {
    COUNTED.set(0);
    run();
    COUNTED.get()
}

/// Adds `bytes` to the bytes this thread's readers went through.
pub(crate) fn count(bytes: usize) {
    COUNTED.set(COUNTED.get().saturating_add(bytes));
}

/// Checks that `read`, which gives the bytes counted for a number of references, grows in step with it.
/// Comparing the two steps leaves out the bytes every file has, such as the AAF dictionaries. The
/// check fails too when the counter does not see the growing part.
pub(crate) fn assert_linear(read: impl Fn(usize) -> usize) {
    let bytes = [N, 2 * N, 4 * N].map(read);
    let (first, second) = (bytes[1].saturating_sub(bytes[0]), bytes[2].saturating_sub(bytes[1]));
    assert!(second * 2 > first * 3 && second * 2 < first * 5, "{bytes:?} bytes counted for {N} references, twice and four times as many");
}

/// The document in `bytes`, and the bytes counted while it was read.
pub(crate) fn read(bytes: &[u8], reader: fn(&[u8], &mut Report) -> crate::Result<Document>) -> (Document, usize) {
    COUNTED.set(0);
    let doc = reader(bytes, &mut Report::default()).unwrap();
    (doc, COUNTED.get())
}

fn aaf_bytes(doc: &Document) -> Vec<u8> {
    aaf::write(doc, &aaf::WriteOptions { identity: IDENTITY, small_sectors: false }, &mut Report::default()).unwrap()
}

/// `n` two-frame clips of `source`, each with a name of its own.
pub(crate) fn clips(source: usize, n: usize) -> Vec<CItem> {
    (0..n).map(|i| clip(FrameRate::FPS_25, source, 0, 2, &format!("clip {i:04}"))).collect()
}

#[test]
fn aaf_clips_of_one_source_with_markers() {
    assert_linear(|n| {
        let mut doc = sound_only(None);
        doc.sources[0].markers = (0..n)
            .map(|i| CMarker {
                start: FrameRate::FPS_25.tick_of(i as i64),
                duration: Tick::ZERO,
                name: format!("marker {i:04}"),
                comment: "a note".into(),
                color: None,
            })
            .collect();
        doc.compositions[0].tracks[0].items = clips(0, n);
        let (back, counted) = read(&aaf_bytes(&doc), aaf::read);
        assert_eq!((back.compositions[0].tracks[0].items.len(), back.sources[0].markers.len()), (n, n));
        counted
    });
}

#[test]
fn aaf_clips_of_one_nested_composition() {
    assert_linear(|n| {
        let rate = FrameRate::FPS_25;
        let mut nest = source("seq:1", "Inner", CKind::Sound, rate, 16, None);
        (nest.path, nest.nested) = (None, Some(0));
        let doc = Document {
            compositions: vec![composition("S", rate, vec![track(CKind::Sound, "A1", 1, clips(1, n))])],
            sources: vec![source("item:1", "/m/a.wav", CKind::Sound, rate, 16, None), nest],
            nested: vec![composition("Inner", rate, vec![track(CKind::Sound, "A1", 1, clips(0, n))])],
        };
        let (back, counted) = read(&aaf_bytes(&doc), aaf::read);
        assert_eq!(back.nested.len(), 1);
        assert_eq!([&back.compositions[0], &back.nested[0]].map(|c| c.tracks[0].items.len()), [n, n]);
        counted
    });
}

#[test]
fn omf_clips_of_one_source() {
    assert_linear(|n| {
        let mut doc = sound_only(None);
        doc.compositions[0].tracks[0].items = clips(0, n);
        let bytes = omf::write(&doc, &IDENTITY, &mut Report::default()).unwrap();
        let (back, counted) = read(&bytes, omf::read);
        let tracks = &back.compositions[0].tracks;
        assert!(!tracks.is_empty());
        assert!(tracks.iter().all(|t| t.items.len() == n && t.items.iter().all(|i| matches!(i, CItem::Clip(_)))));
        counted
    });
}

#[test]
fn the_omf_writer_does_not_search_all_media_items_for_each_source() {
    // eight sources in each media item
    assert_linear(|n| {
        let doc = channels_of_files(n, 4);
        keys_compared(7 * n, || assert!(omf::write(&doc, &IDENTITY, &mut Report::default()).is_ok()))
    });
}

/// Builds OMF files with structures the writer does not make.
pub(crate) struct Omf {
    pub(crate) w: Writer,
    /// The edit rate, over 1, that the slots made from now on say they have.
    pub(crate) rate: Option<u32>,
    sound: u32,
}

impl Omf {
    pub(crate) fn new() -> Omf {
        let mut omf = Omf { w: Writer::new(), rate: None, sound: 0 };
        omf.sound = omf.obj(b"DDEF");
        omf.w.set(omf.sound, "OMFI:DDEF:DataKindID", "omfi:UniqueName", b"omfi:data:Sound\0");
        omf
    }

    pub(crate) fn obj(&mut self, class: &[u8; 4]) -> u32 {
        let id = self.w.new_object();
        self.w.set(id, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
        id
    }

    /// A sound component of 100 samples.
    pub(crate) fn component(&mut self, class: &[u8; 4]) -> u32 {
        let id = self.obj(class);
        self.w.set(id, "OMFI:CPNT:DataKind", "omfi:ObjRef", &self.sound.to_be_bytes());
        self.w.set(id, "OMFI:CPNT:Length", "omfi:Length32", &100u32.to_be_bytes());
        id
    }

    /// Sets an object reference array property.
    pub(crate) fn list(&mut self, obj: u32, property: &str, targets: &[u32]) {
        let mut v = (targets.len() as u16).to_be_bytes().to_vec();
        v.extend(targets.iter().flat_map(|t| t.to_be_bytes()));
        self.w.set_with_references(obj, property, "omfi:ObjRefArray", &v, targets);
    }

    /// A sequence with the given components and a declared length of 100 units.
    pub(crate) fn sequence(&mut self, components: &[u32]) -> u32 {
        let id = self.component(b"SEQU");
        self.list(id, "OMFI:SEQU:Components", components);
        id
    }

    /// A composition mob with one slot for each of `segments`, on tracks 1, 2 and so on.
    pub(crate) fn composition(&mut self, id: u8, segments: &[u32]) -> u32 {
        self.mob(b"CMOB", &[id; 12], segments)
    }

    /// A mob of `class` with the slots of [`Omf::composition`].
    pub(crate) fn mob(&mut self, class: &[u8; 4], id: &[u8; 12], segments: &[u32]) -> u32 {
        let tracks: Vec<_> = (1u32..).zip(segments).map(|(number, &segment)| (number, None, segment)).collect();
        self.mob_with_tracks(class, id, &tracks)
    }

    /// A mob of `class` with a slot for each track id, physical track and segment in `tracks`.
    pub(crate) fn mob_with_tracks(&mut self, class: &[u8; 4], id: &[u8; 12], tracks: &[(u32, Option<u32>, u32)]) -> u32 {
        let slots: Vec<u32> = tracks
            .iter()
            .map(|(number, physical, segment)| {
                let (slot, desc) = (self.obj(b"MSLT"), self.obj(b"TRKD"));
                self.w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &segment.to_be_bytes());
                self.w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &desc.to_be_bytes());
                self.w.set(desc, "OMFI:TRKD:TrackID", "omfi:UInt32", &number.to_be_bytes());
                if let Some(rate) = self.rate {
                    self.w.set(slot, "OMFI:MSLT:EditRate", "omfi:Rational", &[rate.to_be_bytes(), 1u32.to_be_bytes()].concat());
                }
                if let Some(physical) = physical {
                    self.w.set(desc, "OMFI:TRKD:PhysicalTrack", "omfi:UInt32", &physical.to_be_bytes());
                }
                slot
            })
            .collect();
        let mob = self.obj(class);
        self.w.set(mob, "OMFI:MOBJ:MobID", "omfi:UID", id);
        self.list(mob, "OMFI:MOBJ:Slots", &slots);
        mob
    }

    pub(crate) fn finish(mut self, mobs: &[u32]) -> Vec<u8> {
        let head = self.obj(b"HEAD");
        self.list(head, "OMFI:HEAD:Mobs", mobs);
        self.w.finish()
    }
}

/// The bytes counted for `count` sequences that all name one component list of `len` gaps and one
/// reference list, each stored once in the file.
fn shared_sequences(count: usize, len: usize) -> usize {
    let mut omf = Omf::new();
    let fills: Vec<u32> = (0..len).map(|_| omf.component(b"FILL")).collect();
    let first = omf.sequence(&fills);
    let mut sequences = vec![first];
    for _ in 1..count {
        let id = omf.w.new_object();
        omf.w.share_values(id, first);
        sequences.push(id);
    }
    let mob = omf.composition(1, &sequences);
    let (back, counted) = read(&omf.finish(&[mob]), omf::read);
    let tracks = &back.compositions[0].tracks;
    assert_eq!(tracks.len(), count);
    assert!(tracks.iter().all(|t| t.items.len() == len));
    counted
}

#[test]
fn omf_sequences_that_share_their_values() {
    assert_linear(|n| shared_sequences(n, 8));
    assert_linear(|n| shared_sequences(8, n));
}

/// The slot lookup takes the start of the track description and track id values, so the length of
/// these values does not count.
#[test]
fn omf_track_values_are_read_only_as_far_as_needed() {
    let counted = [4usize, 4096].map(|len| {
        let mut omf = Omf::new();
        let fill = omf.component(b"FILL");
        let clip = omf.component(b"SCLP");
        omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[1; 12]);
        omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &7u32.to_be_bytes());
        let (slot, desc) = (omf.obj(b"MSLT"), omf.obj(b"TRKD"));
        for (obj, property, value) in [(slot, "OMFI:MSLT:TrackDesc", desc), (desc, "OMFI:TRKD:TrackID", 7)] {
            let mut long = value.to_be_bytes().to_vec();
            long.resize(len, 0);
            omf.w.set(obj, property, "test:Long", &long);
        }
        omf.w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &fill.to_be_bytes());
        let nested = omf.obj(b"CMOB");
        omf.w.set(nested, "OMFI:MOBJ:MobID", "omfi:UID", &[1; 12]);
        omf.list(nested, "OMFI:MOBJ:Slots", &[slot; 8]);
        let mob = omf.composition(2, &[clip]);
        let (back, counted) = read(&omf.finish(&[mob, nested]), omf::read);
        assert_eq!(back.compositions.len(), 1);
        counted
    });
    assert_eq!(counted[0], counted[1]);
}

/// `n` slots share one track description with `n` properties before its track id. The lookup of the
/// track id must not pass all of them for every slot.
#[test]
fn omf_slots_of_one_track_description_with_many_properties() {
    assert_linear(|n| {
        let mut omf = Omf::new();
        let desc = omf.obj(b"TRKD");
        for i in 0..n {
            omf.w.set(desc, &format!("test:Property{i:04}"), "test:Bytes", &[1]);
        }
        omf.w.set(desc, "OMFI:TRKD:TrackID", "omfi:UInt32", &7u32.to_be_bytes());
        let slots: Vec<u32> = (0..n)
            .map(|_| {
                let slot = omf.obj(b"MSLT");
                omf.w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &desc.to_be_bytes());
                slot
            })
            .collect();
        let nested = omf.obj(b"CMOB");
        omf.w.set(nested, "OMFI:MOBJ:MobID", "omfi:UID", &[1; 12]);
        omf.list(nested, "OMFI:MOBJ:Slots", &slots);
        let clip = omf.component(b"SCLP");
        omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[1; 12]);
        omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &7u32.to_be_bytes());
        let mob = omf.composition(2, &[clip]);
        let bytes = omf.finish(&[mob, nested]);
        PASSED.set(0);
        let (back, _) = read(&bytes, omf::read);
        assert_eq!(back.compositions.len(), 1);
        PASSED.get()
    });
}

/// The reader does not follow a clip of another composition: each one becomes a gap. It looks up the
/// slot each clip points at, a different one for every clip.
#[test]
fn omf_clips_of_one_nested_composition() {
    assert_linear(|n| {
        let mut omf = Omf::new();
        let fills: Vec<u32> = (0..n).map(|_| omf.component(b"FILL")).collect();
        let nested = omf.composition(1, &fills);
        let clips: Vec<u32> = (1..=n as u32)
            .map(|number| {
                let clip = omf.component(b"SCLP");
                omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[1; 12]);
                omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &number.to_be_bytes());
                clip
            })
            .collect();
        let outer = omf.sequence(&clips);
        let mob = omf.composition(2, &[outer]);
        let (back, counted) = read(&omf.finish(&[mob, nested]), omf::read);
        assert_eq!(back.compositions.len(), 1);
        assert_eq!(back.compositions[0].tracks[0].items.len(), n);
        counted
    });
}
