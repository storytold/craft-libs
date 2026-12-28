//! Sources that take their audio or their markers from one mob of an AAF file share one copy of them.

use std::sync::Arc;

use craft_timeline::{FrameRate, Tick};

use super::ids::{cls, pid};
use super::read::MARKER_WARNING;
use super::store::{self, Obj, Value};
use super::tests::{clip_components, objs_mut, read_with_report, strong_mut, written};
use crate::model::{CKind, CMarker, Document};
use crate::testdoc::{clip, composition, pcm_ramp, sound_only, source, track};

fn content(root: &mut Obj) -> &mut Obj {
    strong_mut(strong_mut(root, pid::ROOT_HEADER), pid::CONTENT)
}

/// Three master mobs lead to one file mob with embedded audio, as samples alone and as a WAVE file.
#[test]
fn master_mobs_of_one_file_share_its_embedded_audio() {
    let pcm = pcm_ramp(480, 2, 3);
    for essence in [pcm.clone(), craft_audio::pcm_wav_file(&pcm, 2, 48_000, 16)] {
        let mut doc = sound_only(Some(pcm.clone()));
        doc.compositions[0].tracks[0].items = crate::growth_tests::clips(0, 3);
        let mut root = store::read(&written(&doc, false)).unwrap();
        let content = content(&mut root);
        objs_mut(content, pid::ESSENCE_DATA)[0].set(pid::ESSENCE_STREAM, Value::Stream(essence));
        let mobs = objs_mut(content, pid::MOBS);
        let master = mobs.iter().find(|m| m.class == cls::MASTER_MOB).unwrap().clone();
        let edit = mobs.iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
        for (id, clip) in (1..).zip(clip_components(edit)) {
            clip.set(pid::SOURCE_ID, Value::Data(vec![id; 32]));
        }
        mobs.extend([1, 2, 3].map(|id| {
            let mut copy = master.clone();
            copy.set(pid::MOB_ID, Value::Data(vec![id; 32]));
            copy
        }));
        let (back, report) = read_with_report(&root);
        assert!(!report.has_warnings(), "{report}");
        let audio: Vec<_> = back.sources.iter().map(|s| s.embedded.as_ref().unwrap()).collect();
        assert_eq!(audio.len(), 3);
        assert_eq!(audio[0][..], pcm[..]);
        assert_eq!([1, 2].map(|i| Arc::ptr_eq(audio[0], audio[i])), [true; 2]);
    }
}

/// A file mob with three sound slots, whose descriptor and embedded WAVE file give different numbers of
/// channels. A source's channel is one that the WAVE file has.
#[test]
fn a_slots_channel_is_one_of_the_embedded_audio() {
    let pcm = pcm_ramp(480, 1, 3);
    for (described, stored, expected) in
        [(3u32, 1, [(None, 1, 1); 3]), (1, 2, [(None, 2, 2); 3]), (3, 2, [(Some(0), 1, 2), (Some(1), 1, 2), (Some(1), 1, 2)])]
    {
        let mut doc = sound_only(Some(pcm.clone()));
        doc.compositions[0].tracks[0].items = crate::growth_tests::clips(0, 3);
        let mut root = store::read(&written(&doc, false)).unwrap();
        let content = content(&mut root);
        let essence = craft_audio::pcm_wav_file(&pcm, stored, 48_000, 16);
        objs_mut(content, pid::ESSENCE_DATA)[0].set(pid::ESSENCE_STREAM, Value::Stream(essence));
        let mobs = objs_mut(content, pid::MOBS);
        let is_file = |m: &&mut Obj| m.strong(pid::ESSENCE_DESCRIPTION).is_some_and(|d| d.get(pid::CHANNELS).is_some());
        let file = mobs.iter_mut().find(is_file).unwrap();
        strong_mut(file, pid::ESSENCE_DESCRIPTION).set(pid::CHANNELS, Value::Data(described.to_le_bytes().to_vec()));
        let slots = objs_mut(file, pid::SLOTS);
        *slots = vec![slots[0].clone(); 3];
        for (number, slot) in (1u32..).zip(slots) {
            slot.set(pid::SLOT_ID, Value::Data(number.to_le_bytes().to_vec()));
            slot.set(pid::PHYSICAL_TRACK_NUMBER, Value::Data(number.to_le_bytes().to_vec()));
        }
        let id = file.mob_id(pid::MOB_ID).unwrap();
        let edit = mobs.iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
        for (number, clip) in (1u32..).zip(clip_components(edit)) {
            clip.set(pid::SOURCE_ID, Value::Data(id.to_vec()));
            clip.set(pid::SOURCE_MOB_SLOT_ID, Value::Data(number.to_le_bytes().to_vec()));
        }
        let (back, report) = read_with_report(&root);
        assert!(!report.has_warnings(), "{report}");
        let channels: Vec<_> = back.sources.iter().map(|s| (s.channel, s.channels, s.file_channels)).collect();
        assert_eq!(channels, expected, "{described} described, {stored} stored");
    }
}

fn marker(frame: i64, comment: String) -> CMarker {
    CMarker { start: FrameRate::FPS_25.tick_of(frame), duration: Tick::ZERO, name: "m".into(), comment, color: None }
}

/// A file with one master mob that holds `markers` and a slot at each of `rates`, each for a source of its
/// own. The event slot of the markers keeps its rate, 48,000 a second, when `own_rate` is set.
fn one_master(rates: &[(i64, i64)], markers: Vec<CMarker>, own_rate: bool) -> Obj {
    let rate = FrameRate::FPS_25;
    let mut sources: Vec<_> = (0..rates.len()).map(|i| source("item:1", &format!("/m/{i}.wav"), CKind::Sound, rate, 16, None)).collect();
    sources[0].markers = markers.into();
    let tracks = (0..rates.len()).map(|i| track(CKind::Sound, "A", i as u32 + 1, vec![clip(rate, i, 0, 2, "c")])).collect();
    let doc = Document { compositions: vec![composition("S", rate, tracks)], sources, nested: Vec::new() };
    let mut root = store::read(&written(&doc, false)).unwrap();
    let master = objs_mut(content(&mut root), pid::MOBS).iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    let (events, slots): (Vec<_>, Vec<_>) = objs_mut(master, pid::SLOTS).iter_mut().partition(|s| s.class == cls::EVENT_MOB_SLOT);
    assert_eq!((events.len(), slots.len()), (1, rates.len()));
    for (slot, &(num, den)) in slots.into_iter().zip(rates) {
        slot.set(pid::EDIT_RATE, Value::Data(store::rational(num, den)));
    }
    for slot in events {
        assert_eq!(slot.rational(pid::EVENT_EDIT_RATE), Some((48_000, 1)));
        slot.props.retain(|(p, _)| own_rate || *p != pid::EVENT_EDIT_RATE);
    }
    root
}

#[test]
fn slots_of_one_master_mob_share_its_markers() {
    let markers = vec![marker(5, "one".into()), marker(9, "two".into())];
    let mut root = one_master(&[(25, 1), (50, 1), (100, 1)], markers.clone(), true);
    // an event slot without a rate does not count when it has no markers
    let master = objs_mut(content(&mut root), pid::MOBS).iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    let slots = objs_mut(master, pid::SLOTS);
    let mut empty = slots.iter().find(|s| s.class == cls::EVENT_MOB_SLOT).unwrap().clone();
    empty.set(pid::SLOT_ID, Value::Data(99u32.to_le_bytes().to_vec()));
    empty.props.retain(|(p, _)| *p != pid::EVENT_EDIT_RATE);
    objs_mut(strong_mut(&mut empty, pid::SEGMENT), pid::COMPONENTS).clear();
    slots.push(empty);
    let (back, report) = read_with_report(&root);
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(back.sources.len(), 3);
    assert_eq!(back.sources[0].markers[..], markers[..]);
    assert_eq!([1, 2].map(|i| Arc::ptr_eq(&back.sources[0].markers, &back.sources[i].markers)), [true; 2]);
}

/// Markers without a rate of their own take the rate of the slot, so only slots of one rate share them.
#[test]
fn markers_without_a_rate_are_shared_by_the_slots_of_one_rate() {
    // 50/2 is the same rate as 25/1
    let (back, report) = read_with_report(&one_master(&[(25, 1), (50, 1), (50, 2)], vec![marker(5, "one".into())], false));
    assert!(!report.has_warnings(), "{report}");
    let starts: Vec<_> = back.sources.iter().map(|s| s.markers.iter().map(|m| m.start).collect::<Vec<_>>()).collect();
    // frame 5 at 25 a second is stored as position 9,600 at 48,000 a second
    let [slow, fast] = [25, 50].map(|rate| vec![FrameRate::new(rate, 1).tick_of(9_600)]);
    assert_eq!(starts, [slow.clone(), fast, slow]);
    assert!(Arc::ptr_eq(&back.sources[0].markers, &back.sources[2].markers));
}

/// Ten slots of different rates need about 2 MB of markers each. The first list is free and eight more fit
/// in 16 MiB. The last clip gets to its slot through an outer master mob, whose own marker does not take
/// the place of the ones left out.
#[test]
fn markers_read_again_for_other_rates_stop_at_the_limit() {
    let rates: Vec<_> = (25..35).map(|rate| (rate, 1)).collect();
    let markers: Vec<_> = (0..64).map(|i| marker(i, "x".repeat(32_000))).collect();
    let mut root = one_master(&rates, markers, false);
    let mobs = objs_mut(content(&mut root), pid::MOBS);
    let mut outer = mobs.iter().find(|m| m.class == cls::MASTER_MOB).unwrap().clone();
    let inner_id = outer.data(pid::MOB_ID).unwrap().to_vec();
    outer.set(pid::MOB_ID, Value::Data(vec![0x5A; 32]));
    for slot in objs_mut(&mut outer, pid::SLOTS) {
        if slot.class == cls::EVENT_MOB_SLOT {
            slot.set(pid::EVENT_EDIT_RATE, Value::Data(store::rational(25, 1)));
            objs_mut(strong_mut(slot, pid::SEGMENT), pid::COMPONENTS).truncate(1);
        } else {
            let id = slot.data(pid::SLOT_ID).unwrap().to_vec();
            let to_inner = strong_mut(slot, pid::SEGMENT);
            to_inner.set(pid::SOURCE_ID, Value::Data(inner_id.clone()));
            to_inner.set(pid::SOURCE_MOB_SLOT_ID, Value::Data(id));
        }
    }
    let edit = mobs.iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let mut last: Vec<_> = objs_mut(edit, pid::SLOTS)
        .iter_mut()
        .map(|slot| strong_mut(slot, pid::SEGMENT))
        .filter(|segment| segment.class == cls::SEQUENCE)
        .flat_map(|segment| objs_mut(segment, pid::COMPONENTS))
        .filter(|c| c.class == cls::SOURCE_CLIP && c.u32(pid::SOURCE_MOB_SLOT_ID) == Some(10))
        .collect();
    assert_eq!(last.len(), 1);
    last[0].set(pid::SOURCE_ID, Value::Data(vec![0x5A; 32]));
    mobs.push(outer);
    let (back, report) = read_with_report(&root);
    let counts: Vec<_> = back.sources.iter().map(|s| s.markers.len()).collect();
    assert_eq!(counts, [64, 64, 64, 64, 64, 64, 64, 64, 64, 0]);
    assert!(report.mentions(MARKER_WARNING), "{report}");
}
