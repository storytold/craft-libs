//! The reader looks up what clips and sources ask of a mob once for each mob. The writer goes through a
//! shared marker list once, and finds the media item, file and slot of a source without a search. The tests
//! count the properties and keys that lookups compare and the bytes of markers gone through; they never
//! measure time.

use std::sync::Arc;

use craft_timeline::{FrameRate, Tick};

use super::ids::{cls, pid};
use super::store::{self, Obj, Value};
use super::tests::{objs_mut, read_with_report, strong_mut, written};
use super::{read, turnover};
use crate::growth_tests::{assert_linear, clips, counted, keys_compared, passed};
use crate::model::{CKind, CMarker, Document};
use crate::testdoc::{channels_of_files, clip, composition, source, track};
use crate::{Error, Report};

const RATE: FrameRate = FrameRate::FPS_25;

/// Clips of the shorter file; the longer one has twice as many.
const CLIPS: usize = 64;

fn mobs(root: &mut Obj) -> &mut Vec<Obj> {
    objs_mut(strong_mut(strong_mut(root, pid::ROOT_HEADER), pid::CONTENT), pid::MOBS)
}

fn bytes(root: &Obj) -> Vec<u8> {
    store::write(root, craft_cfb::Version::V4).unwrap()
}

/// Puts `n` properties that no reader asks for before the ones of `o`.
fn pad(o: &mut Obj, n: u16) {
    o.props.splice(0..0, (0..n).map(|i| (0xF000 + i, Value::Data(vec![0]))));
}

/// "S" with `n` clips of `a.wav`, or of a composition that has one clip of it.
fn cut(n: usize, nested: bool) -> Document {
    let sound = |name, items| composition(name, RATE, vec![track(CKind::Sound, "A1", 1, items)]);
    let mut sources = vec![source("item:1", "/m/a.wav", CKind::Sound, RATE, 16, Some(50))];
    if !nested {
        return Document { compositions: vec![sound("S", clips(0, n))], sources, nested: Vec::new() };
    }
    let mut nest = source("seq:1", "Inner", CKind::Sound, RATE, 16, None);
    (nest.path, nest.nested) = (None, Some(0));
    sources.push(nest);
    Document { compositions: vec![sound("S", clips(1, n))], sources, nested: vec![sound("Inner", clips(0, 1))] }
}

/// The file of `doc` with `slots` more slots before the ones of each mob but "S", and `props` more
/// properties in each of these mobs, their slots, segments and descriptors.
fn padded(doc: &Document, slots: u32, props: u16) -> Vec<u8> {
    let mut root = store::read(&written(doc, false)).unwrap();
    let mut changed = 0;
    for mob in mobs(&mut root).iter_mut().filter(|m| m.string(pid::MOB_NAME).as_deref() != Some("S")) {
        let own = objs_mut(mob, pid::SLOTS);
        for slot in own.iter_mut() {
            pad(strong_mut(slot, pid::SEGMENT), props);
            pad(slot, props);
        }
        let mut more = vec![own[0].clone(); slots as usize];
        for (id, slot) in (1_000u32..).zip(&mut more) {
            slot.set(pid::SLOT_ID, Value::Data(id.to_le_bytes().to_vec()));
        }
        own.splice(0..0, more);
        if mob.strong(pid::ESSENCE_DESCRIPTION).is_some() {
            pad(strong_mut(mob, pid::ESSENCE_DESCRIPTION), props);
        }
        pad(mob, props);
        changed += 1;
    }
    assert!(changed >= 2, "a master mob and a file mob");
    bytes(&root)
}

/// The properties compared for [`CLIPS`] more clips.
fn cost_of_clips<T>(nested: bool, slots: u32, props: u16, reader: impl Fn(&[u8]) -> Result<T, Error>) -> usize {
    let [few, many] = [CLIPS, 2 * CLIPS].map(|n| {
        let file = padded(&cut(n, nested), slots, props);
        passed(|| assert!(reader(&file).is_ok()))
    });
    assert!(many >= few + CLIPS, "the counter sees the clips: {few}, {many}");
    many - few
}

#[test]
fn a_clip_costs_the_same_however_many_slots_and_properties_its_mobs_have() {
    let read = |file: &[u8]| {
        let mut report = Report::default();
        let doc = read(file, &mut report)?;
        assert!(!report.has_warnings(), "{report}");
        Ok(doc)
    };
    for nested in [false, true] {
        let plain = cost_of_clips(nested, 0, 0, read);
        assert_eq!(cost_of_clips(nested, 200, 0, read), plain, "more slots, nested: {nested}");
        assert_eq!(cost_of_clips(nested, 0, 200, read), plain, "more properties, nested: {nested}");
    }
}

/// A file can have many media items that no clip uses.
#[test]
fn a_mob_that_no_clip_leads_to_is_not_searched() {
    let [few, many] = [1, 200].map(|slots| {
        let mut root = store::read(&written(&cut(1, false), false)).unwrap();
        let mobs = mobs(&mut root);
        let mut unused = mobs.iter().find(|m| m.class == cls::MASTER_MOB).unwrap().clone();
        unused.set(pid::MOB_ID, Value::Data(vec![7; 32]));
        let own = objs_mut(&mut unused, pid::SLOTS);
        *own = vec![own[0].clone(); slots];
        mobs.push(unused);
        let file = bytes(&root);
        passed(|| assert_eq!(read(&file, &mut Report::default()).unwrap().sources.len(), 1))
    });
    assert_eq!(few, many);
}

#[test]
fn a_turnover_clip_costs_the_same_however_many_slots_its_mobs_have() {
    let read = |file: &[u8]| turnover::read(file, None);
    assert_eq!(cost_of_clips(false, 200, 0, read), cost_of_clips(false, 0, 0, read));
}

/// One file with `n` channels, each of them a source with a clip on a track of its own.
fn channels_of_one_file(n: usize) -> Document {
    let mut channel = source("item:1", "/m/a.wav", CKind::Sound, RATE, 16, Some(50));
    (channel.channels, channel.file_channels) = (1, n as u32);
    let sources = (0..n as u32).map(|i| crate::model::Source { channel: Some(i), ..channel.clone() }).collect();
    let tracks = (0..n).map(|i| track(CKind::Sound, "A", i as u32 + 1, vec![clip(RATE, i, 0, 2, "c")])).collect();
    Document { compositions: vec![composition("S", RATE, tracks)], sources, nested: Vec::new() }
}

fn write_it(doc: &Document) {
    assert!(!written(doc, false).is_empty());
}

/// Each media item has eight sources. The media item is known for seven of them, and the file for four.
#[test]
fn the_writer_does_not_search_all_media_items_for_each_source() {
    assert_linear(|n| {
        let doc = channels_of_files(n, 4);
        keys_compared((7 + 4) * n, || write_it(&doc))
    });
}

/// The media item is known for all sources but the first, and the file for every second channel.
#[test]
fn the_writer_does_not_search_all_files_of_a_media_item_for_each_source() {
    assert_linear(|n| {
        let doc = channels_of_files(1, n);
        keys_compared((2 * n - 1) + n, || write_it(&doc))
    });
}

#[test]
fn the_writer_does_not_search_all_slots_of_a_file_for_each_channel() {
    assert_linear(|n| {
        let doc = channels_of_one_file(n);
        passed(|| write_it(&doc))
    });
}

/// Each source comes from another file or media item than the one before it.
#[test]
fn media_items_and_files_are_written_in_the_order_of_their_first_sources() {
    let mut root = store::read(&written(&channels_of_files(4, 3), false)).unwrap();
    let found: Vec<_> = mobs(&mut root)
        .iter()
        .filter(|m| m.class != cls::COMPOSITION_MOB)
        .map(|m| (m.string(pid::MOB_NAME).unwrap(), m.objs(pid::SLOTS).iter().map(|s| s.u32(pid::SLOT_ID).unwrap()).collect::<Vec<_>>()))
        .collect();
    let expected: Vec<_> = (0..4)
        .flat_map(|m| {
            let file = |f| (format!("{m}-{f}.wav"), vec![1, 2]);
            // the master mob, the files and the tape with its timecode
            [(format!("{m}-0.wav"), (1..=6).collect()), file(0), file(1), file(2), (format!("{m}-0"), (1..=7).collect())]
        })
        .collect();
    assert_eq!(found, expected);
}

/// Each of `n` sources is one channel of a file with `n` channels, which has a slot for each in its master
/// mob, its file mob and its tape. The tape's timecode comes last.
#[test]
fn sources_of_one_file_do_not_go_through_all_its_slots_each() {
    assert_linear(|n| {
        let mut root = store::read(&written(&channels_of_one_file(n), false)).unwrap();
        for mob in mobs(&mut root).iter_mut().filter(|m| m.class == cls::SOURCE_MOB) {
            pad(strong_mut(mob, pid::ESSENCE_DESCRIPTION), n as u16);
            let slots = objs_mut(mob, pid::SLOTS);
            assert!(slots.len() >= n);
            if strong_mut(&mut slots[0], pid::SEGMENT).class == cls::TIMECODE {
                slots.rotate_left(1);
            }
        }
        let file = bytes(&root);
        let mut found = Vec::new();
        let compared = passed(|| found = read(&file, &mut Report::default()).unwrap().sources);
        let of_file: Vec<_> = found.iter().map(|s| (s.channel, s.start_tc)).collect();
        assert_eq!(of_file, (0..n as u32).map(|i| (Some(i), Some(50))).collect::<Vec<_>>());
        compared
    });
}

/// A later slot with the id of the master mob's slot leads to a mob that is not there.
#[test]
fn the_first_of_two_slots_with_one_id_counts() {
    let mut root = store::read(&written(&cut(2, false), false)).unwrap();
    let master = mobs(&mut root).iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    let slots = objs_mut(master, pid::SLOTS);
    let mut later = slots[0].clone();
    strong_mut(&mut later, pid::SEGMENT).set(pid::SOURCE_ID, Value::Data(vec![7; 32]));
    slots.push(later);
    let (back, report) = read_with_report(&root);
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(back.sources.iter().map(|s| s.path.as_deref()).collect::<Vec<_>>(), [Some("/m/a.wav")]);
    assert!(turnover::read(&bytes(&root), None).is_ok());
}

fn marker(frame: i64, comment: &str) -> CMarker {
    CMarker { start: RATE.tick_of(frame), duration: Tick::ZERO, name: "m".into(), comment: comment.into(), color: None }
}

/// One media item with a source for each of `lists`.
fn with_markers(lists: Vec<Arc<[CMarker]>>) -> Document {
    let tracks = (0..lists.len()).map(|i| track(CKind::Sound, "A", i as u32 + 1, vec![clip(RATE, i, 0, 2, "c")])).collect();
    let sources = (0..)
        .zip(lists)
        .map(|(i, markers)| crate::model::Source { markers, ..source("item:1", &format!("/m/{i}.wav"), CKind::Sound, RATE, 16, None) })
        .collect();
    Document { compositions: vec![composition("S", RATE, tracks)], sources, nested: Vec::new() }
}

/// The markers that the file of `doc` has for its first source.
fn markers_back(file: &[u8]) -> Vec<CMarker> {
    read(file, &mut Report::default()).unwrap().sources[0].markers.to_vec()
}

#[test]
fn the_writer_goes_through_a_marker_list_that_sources_share_once() {
    assert_linear(|n| {
        let markers: Arc<[CMarker]> = (0..n as i64).map(|i| marker(i, "note")).collect();
        let doc = with_markers(vec![Arc::clone(&markers); n]);
        let mut file = Vec::new();
        let passed = counted(|| file = written(&doc, false));
        assert_eq!(markers_back(&file), markers[..]);
        passed
    });
}

/// Two markers with one place and one name, in a list that two sources each have a copy of.
#[test]
fn a_repeated_marker_is_written_once_when_another_one_is_between() {
    let markers = [marker(5, "one"), marker(5, "two")];
    let file = written(&with_markers(vec![markers.clone().into(), markers.clone().into()]), false);
    assert_eq!(markers_back(&file), markers);
}
