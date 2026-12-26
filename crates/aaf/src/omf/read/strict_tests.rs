//! Source metadata and traversal regressions from FilmCraft PR #3339 by @thecyberbutler.
use super::*;
use crate::omf::bento::Writer;

const FILE: u32 = 1_000_000;
const TAPE: u32 = FILE + 1;
const SLOT: u32 = FILE + 2;
const TRACK: u32 = FILE + 3;
const CLIP: u32 = FILE + 4;
const DESC: u32 = FILE + 5;
const LOCATOR: u32 = FILE + 6;
const TAPE_SLOT: u32 = FILE + 7;
const TIMECODE: u32 = FILE + 8;
const LATER_LOCATOR: u32 = FILE + 9;
const LATER_TAPE_SLOT: u32 = FILE + 10;
const LATER_TIMECODE: u32 = FILE + 11;
const FILE_UID: Uid = [1; 12];
const TAPE_UID: Uid = [2; 12];

fn reference(w: &mut Writer, object: u32, property: &str, target: u32) {
    w.set(object, property, "omfi:ObjRef", &target.to_be_bytes());
}

fn references(w: &mut Writer, object: u32, property: &str, targets: &[u32]) {
    let mut value = u16::try_from(targets.len()).unwrap().to_be_bytes().to_vec();
    for target in targets {
        value.extend_from_slice(&target.to_be_bytes());
    }
    w.set(object, property, "omfi:ObjRefArray", &value);
}

fn source_fixture(locators: usize, slots: usize, tape_slots: usize) -> Vec<u8> {
    let mut w = Writer::new();
    for (object, class) in
        [(FILE, b"SMOB"), (CLIP, b"SCLP"), (LOCATOR, b"UNXL"), (TIMECODE, b"TCCP"), (LATER_LOCATOR, b"UNXL"), (LATER_TIMECODE, b"TCCP")]
    {
        w.set(object, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
    }
    references(&mut w, FILE, "OMFI:MOBJ:Slots", &vec![SLOT; slots]);
    reference(&mut w, SLOT, "OMFI:MSLT:TrackDesc", TRACK);
    reference(&mut w, SLOT, "OMFI:MSLT:Segment", CLIP);
    w.set(TRACK, "OMFI:TRKD:TrackID", "omfi:UInt32", &1u32.to_be_bytes());
    w.set(SLOT, "OMFI:MSLT:EditRate", "omfi:Rational", &[25i32.to_be_bytes(), 1i32.to_be_bytes()].concat());
    reference(&mut w, FILE, "OMFI:SMOB:MediaDescription", DESC);
    w.set(DESC, "OMFI:MDFL:SampleRate", "omfi:Rational", &[48_000i32.to_be_bytes(), 1i32.to_be_bytes()].concat());
    w.set(DESC, "OMFI:WAVD:Summary", "omfi:DataValue", &craft_audio::essence_pcm::wav_header(0, 2, 48_000, 16));
    let mut locator_list = vec![LOCATOR; locators];
    if locators > 1 {
        locator_list[locators - 1] = LATER_LOCATOR;
    }
    references(&mut w, DESC, "OMFI:MDES:Locator", &locator_list);
    w.set(LOCATOR, "OMFI:UNXL:PathName", "omfi:String", b"first.wav\0");
    w.set(LATER_LOCATOR, "OMFI:UNXL:PathName", "omfi:String", b"later.wav\0");
    w.set(CLIP, "OMFI:SCLP:SourceID", "omfi:UID", &TAPE_UID);
    w.set(CLIP, "OMFI:SCLP:StartTime", "omfi:Position32", &2i32.to_be_bytes());
    let mut tape_list = vec![TAPE_SLOT; tape_slots];
    if tape_slots > 1 {
        tape_list[tape_slots - 1] = LATER_TAPE_SLOT;
    }
    references(&mut w, TAPE, "OMFI:MOBJ:Slots", &tape_list);
    reference(&mut w, TAPE_SLOT, "OMFI:MSLT:Segment", TIMECODE);
    w.set(TIMECODE, "OMFI:TCCP:Start", "omfi:Position32", &90i32.to_be_bytes());
    w.set(TIMECODE, "OMFI:TCCP:FPS", "omfi:UInt16", &25u16.to_be_bytes());
    reference(&mut w, LATER_TAPE_SLOT, "OMFI:MSLT:Segment", LATER_TIMECODE);
    w.set(LATER_TIMECODE, "OMFI:TCCP:Start", "omfi:Position32", &900i32.to_be_bytes());
    w.finish()
}

fn with_reader(bytes: &[u8], budget: usize, test: impl FnOnce(&mut R<'_, '_>)) {
    tests::with_reader(bytes, budget, MAX_DOCUMENT_SEARCH_WORK, |r| {
        r.strict = true;
        r.mobs = HashMap::from([(FILE_UID, FILE), (TAPE_UID, TAPE)]);
        test(r);
    });
}

#[test]
fn source_lookup_lists_exhaust_the_expansion_budget() {
    // Each case exhausts the budget in a different source metadata list. The
    // locator and tape lookup match the first entry but must charge the full list.
    for (locators, slots, tape_slots, budget, object) in [(8, 1, 1, 8, DESC), (0, 4, 0, 7, FILE), (0, 1, 8, 10, TAPE)] {
        let bytes = source_fixture(locators, slots, tape_slots);
        std::panic::catch_unwind(|| {
            with_reader(&bytes, budget, |r| {
                let result = r.resolve(FILE_UID, 1, Tick::ZERO, None, 0);
                assert!(matches!(result, Err(Error::Parse { format: "OMF", message })
                    if message.contains("expansion budget") && message.ends_with(&format!("object {object}"))));
                assert!(r.doc.sources.is_empty());
            });
        })
        .expect("source lookup panicked");
    }
}

#[test]
fn million_object_wide_graph_stops_at_discovery_budget() {
    const OBJECTS: u32 = 1_000_000;
    const ROOT: u32 = 2_000_000;
    const BRANCHES: u32 = 16;
    const FIRST_LEAF: u32 = 10_000;
    const LEAVES: u32 = OBJECTS - BRANCHES - 1;
    let mut w = Writer::new();
    let branches: Vec<u32> = (ROOT + 1..=ROOT + BRANCHES).collect();
    w.set(ROOT, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"SEQU");
    references(&mut w, ROOT, "OMFI:SEQU:Components", &branches);
    let leaves: Vec<u32> = (FIRST_LEAF..FIRST_LEAF + LEAVES).collect();
    for (&branch, children) in branches.iter().zip(leaves.chunks(u16::MAX as usize)) {
        w.set(branch, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"SEQU");
        references(&mut w, branch, "OMFI:SEQU:Components", children);
    }
    // Build the full graph through the shared container's public writer API;
    // its decoded property storage is intentionally private.
    for &leaf in &leaves {
        w.set(leaf, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"FILL");
    }
    let bytes = w.finish();
    with_reader(&bytes, MAX_EXPANSION_VISITS, |r| {
        assert!(r.c.objects.contains_key(&ROOT));
        assert!(branches.iter().chain(&leaves).all(|id| r.c.objects.contains_key(id)));
        assert_eq!(1 + branches.len() + leaves.len(), OBJECTS as usize);
        let mut visited = HashSet::new();
        let mut remaining = MAX_REFERENCE_VISITS;
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.collect_refs(ROOT, &mut HashSet::new(), &mut visited, &mut remaining, 0)))
                .expect("wide graph traversal panicked");
        // The first branch has 65,535 children. Its list no longer fits after
        // the root and branch references, so no leaf may have been visited.
        assert_eq!(result, Err(traversal_error(DISCOVERY_LIMIT, branches[0])));
        assert_eq!(visited, HashSet::from([ROOT, branches[0]]));
        assert_eq!(remaining, MAX_REFERENCE_VISITS - 1 - branches.len());
        assert_eq!(r.budget, MAX_EXPANSION_VISITS);
    });
}

#[test]
fn source_lookup_lists_preserve_path_channels_and_timecode() {
    // Two file slots (read twice), two locators, one segment and two tape slots.
    with_reader(&source_fixture(2, 2, 2), 9, |r| {
        assert_eq!(r.resolve(FILE_UID, 1, Tick(1234), None, 0).unwrap(), Some((0, Tick(1234))));
        assert_eq!(r.budget, 0);
        let source = &r.doc.sources[0];
        assert_eq!(source.path.as_deref(), Some("first.wav"));
        assert_eq!((source.file_channels, source.channels, source.channel), (2, 1, Some(0)));
        assert_eq!((source.start_tc, source.tc_rate), (Some(92), FrameRate::FPS_25));
    });
}

#[test]
fn missing_source_metadata_remains_optional() {
    for missing_tape in [false, true] {
        with_reader(&source_fixture(0, 1, if missing_tape { 8 } else { 0 }), 3, |r| {
            if missing_tape {
                r.mobs.remove(&TAPE_UID);
            }
            assert!(r.resolve(FILE_UID, 1, Tick::ZERO, None, 0).unwrap().is_some());
            let source = &r.doc.sources[0];
            assert_eq!(source.path, None);
            assert_eq!(source.start_tc, None);
            assert_eq!((source.channels, source.channel), (2, None));
        });
    }
}

#[test]
fn reference_budget_counts_only_complete_declared_entries() {
    for (value, expected) in [
        (vec![], vec![]),
        (vec![255], vec![]),
        (vec![255, 255, 0, 0, 0], vec![]),
        (vec![255, 255, 0, 0, 0, 7, 0, 0, 0], vec![7]),
        (vec![0, 0, 0, 0, 0, 7], vec![]),
        (vec![0, 1, 0, 0, 0, 7, 0, 0, 0, 8], vec![7]),
        (vec![0, 2, 0, 0, 0, 7, 0, 0, 0, 8], vec![7, 8]),
    ] {
        let mut w = Writer::new();
        w.set(FILE, "OMFI:MOBJ:Slots", "omfi:ObjRefArray", &value);
        with_reader(&w.finish(), expected.len(), |r| {
            assert_eq!(refs(r.c, FILE, "OMFI:MOBJ:Slots", r.strict, None).unwrap(), expected);
            assert_eq!(r.expansion_refs(FILE, "OMFI:MOBJ:Slots").unwrap(), expected);
            assert_eq!(r.budget, 0);
            assert!(r.expansion_refs(FILE, "OMFI:MDES:Locator").unwrap().is_empty());
        });
    }
}

#[test]
fn discovery_lists_are_checked_before_visiting_any_child() {
    for property in ["OMFI:MOBJ:Slots", "OMFI:SEQU:Components", "OMFI:EFFE:EffectSlots"] {
        let mut w = Writer::new();
        references(&mut w, FILE, property, &[SLOT, SLOT, TRACK]);
        let bytes = w.finish();
        with_reader(&bytes, 0, |r| {
            let mut remaining = 3;
            let mut visited = HashSet::new();
            let result = r.collect_refs(FILE, &mut HashSet::new(), &mut visited, &mut remaining, 0);
            assert_eq!(result, Err(traversal_error(DISCOVERY_LIMIT, FILE)));
            assert_eq!(visited, HashSet::from([FILE]));
            assert_eq!(remaining, 2);

            let mut remaining = 4;
            let mut visited = HashSet::new();
            r.collect_refs(FILE, &mut HashSet::new(), &mut visited, &mut remaining, 0).unwrap();
            assert_eq!(visited, HashSet::from([FILE, SLOT, TRACK]));
            assert_eq!(remaining, 0);
        });
    }
}

#[test]
fn composition_slots_and_sequence_components_fit_exactly_or_fail_at_the_parent() {
    let mut w = Writer::new();
    // Slots without a segment cost one visit each, as do empty fillers.
    references(&mut w, FILE, "OMFI:MOBJ:Slots", &[SLOT; 3]);
    w.set(CLIP, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"SEQU");
    w.set(TRACK, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"FILL");
    references(&mut w, CLIP, "OMFI:SEQU:Components", &[TRACK; 3]);
    let bytes = w.finish();
    with_reader(&bytes, 3, |r| {
        assert_eq!(r.composition(FILE).err(), Some(traversal_error(EXPANSION_LIMIT, FILE)));
        assert_eq!(r.budget, 2);
        r.budget = 4;
        assert!(r.composition(FILE).unwrap().tracks.is_empty());
        assert_eq!(r.budget, 0);
    });
    with_reader(&bytes, 3, |r| {
        assert_eq!(r.segment(CLIP, (25, 1), &mut Vec::new()).err(), Some(traversal_error(EXPANSION_LIMIT, CLIP)));
        assert_eq!(r.budget, 2);
        r.budget = 4;
        assert_eq!(r.segment(CLIP, (25, 1), &mut Vec::new()).unwrap().len(), 3);
        assert_eq!(r.budget, 0);
    });
}

#[test]
fn pending_siblings_cannot_lend_their_visits_to_a_nested_list() {
    let mut w = Writer::new();
    for id in [FILE, CLIP] {
        w.set(id, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"SEQU");
    }
    references(&mut w, FILE, "OMFI:SEQU:Components", &[CLIP, TRACK]);
    references(&mut w, CLIP, "OMFI:SEQU:Components", &[TRACK, TRACK]);
    with_reader(&w.finish(), 4, |r| {
        let mut visited = HashSet::new();
        let mut remaining = 4;
        let result = r.collect_refs(FILE, &mut HashSet::new(), &mut visited, &mut remaining, 0);
        assert_eq!(result, Err(traversal_error(DISCOVERY_LIMIT, CLIP)));
        assert!(!visited.contains(&TRACK));
        assert_eq!(r.segment(FILE, (25, 1), &mut Vec::new()).err(), Some(traversal_error(EXPANSION_LIMIT, CLIP)));
    });
}

#[test]
fn repeated_source_searches_reserve_the_same_work_on_cache_hits() {
    let mut w = Writer::new();
    w.set(FILE, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"SEQU");
    w.set(CLIP, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"SCLP");
    references(&mut w, FILE, "OMFI:SEQU:Components", &[CLIP; 3]);
    // A root, three queued references and one visited clip, twice.
    with_reader(&w.finish(), 10, |r| {
        for _ in 0..2 {
            assert_eq!(r.source_clip(FILE, true).unwrap(), Some(CLIP));
        }
        assert_eq!(r.clip_search.len(), 1);
        assert_eq!(r.budget, 0);
        assert_eq!(r.source_clip(FILE, true), Err(traversal_error(EXPANSION_LIMIT, FILE)));
    });
}

#[test]
fn discovery_accepts_64_edges_and_names_the_first_object_beyond() {
    for edges in [64, 65] {
        let mut w = Writer::new();
        for n in 0..edges {
            reference(&mut w, FILE + n, "OMFI:MSLT:Segment", FILE + n + 1);
        }
        with_reader(&w.finish(), 0, |r| {
            let result = r.collect_refs(FILE, &mut HashSet::new(), &mut HashSet::new(), &mut 100, 0);
            if edges == 64 {
                result.unwrap();
            } else {
                assert!(matches!(result, Err(Error::Parse { message, .. })
                    if message.contains("depth limit") && message.ends_with(&format!("object {}", FILE + edges))));
            }
        });
    }
}
