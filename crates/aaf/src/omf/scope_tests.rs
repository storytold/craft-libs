//! Nested scopes of an OMF file and the scope references in them. The audio of some programs has all its
//! clips in the first slot of a scope, and an effect with a reference to that slot in the last one.

use craft_timeline::Tick;

use super::*;
use crate::growth_tests::Omf;
use crate::model::{CItem, Gain, units_to_ticks};

/// The mob that all clips refer to.
const FILE: [u8; 12] = [1; 12];

/// A clip of 100 units from `start` of the file.
fn clip(omf: &mut Omf, start: u32) -> u32 {
    let clip = omf.component(b"SCLP");
    omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &FILE);
    omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &1u32.to_be_bytes());
    omf.w.set(clip, "OMFI:SCLP:StartTime", "omfi:Position32", &start.to_be_bytes());
    clip
}

fn nest(omf: &mut Omf, slots: &[u32]) -> u32 {
    let nest = omf.component(b"NEST");
    omf.list(nest, "OMFI:NEST:Slots", slots);
    nest
}

/// A reference to the slot `slot` slots back, `scope` scopes outwards.
fn reference(omf: &mut Omf, scope: u32, slot: u32) -> u32 {
    let reference = omf.component(b"SREF");
    omf.w.set(reference, "OMFI:SREF:RelativeScope", "omfi:UInt32", &scope.to_be_bytes());
    omf.w.set(reference, "OMFI:SREF:RelativeSlot", "omfi:UInt32", &slot.to_be_bytes());
    reference
}

/// A gain of one half on `input`.
fn gain(omf: &mut Omf, input: u32) -> u32 {
    gain_with_amplitude(omf, input, Some(&[1u32.to_be_bytes(), 2u32.to_be_bytes()].concat()))
}

fn gain_with_amplitude(omf: &mut Omf, input: u32, amplitude: Option<&[u8]>) -> u32 {
    let kind = omf.obj(b"EDEF");
    omf.w.set(kind, "OMFI:EDEF:EffectID", "omfi:UniqueName", b"omfi:effect:MonoAudioGain\0");
    let level = amplitude.map(|value| {
        let level = omf.component(b"CVAL");
        omf.w.set(level, "OMFI:CVAL:Value", "omfi:DataValue", value);
        (1, level)
    });
    let slots: Vec<_> = std::iter::once((-1i32, input))
        .chain(level)
        .map(|(argument, value)| {
            let slot = omf.obj(b"ESLT");
            omf.w.set(slot, "OMFI:ESLT:ArgID", "omfi:ArgIDType", &argument.to_be_bytes());
            omf.w.set(slot, "OMFI:ESLT:ArgValue", "omfi:ObjRef", &value.to_be_bytes());
            slot
        })
        .collect();
    let effect = omf.component(b"EFFE");
    omf.w.set(effect, "OMFI:EFFE:EffectKind", "omfi:ObjRef", &kind.to_be_bytes());
    omf.list(effect, "OMFI:EFFE:EffectSlots", &slots);
    effect
}

/// The items of a track with the segment that `build` makes, and what was reported.
fn track(build: impl FnOnce(&mut Omf) -> u32) -> (Vec<CItem>, Report) {
    let mut omf = Omf::new();
    let segment = build(&mut omf);
    let composition = omf.composition(2, &[segment]);
    let mobs = [file_mob(&mut omf), composition];
    let mut report = Report::default();
    let mut doc = read(&omf.finish(&mobs), &mut report).unwrap();
    (doc.compositions.remove(0).tracks.remove(0).items, report)
}

/// The mob of an audio file with one track.
fn file_mob(omf: &mut Omf) -> u32 {
    let audio = omf.component(b"SCLP");
    let mob = omf.mob(b"SMOB", &FILE, &[audio]);
    let descriptor = omf.obj(b"WAVD");
    omf.w.set(descriptor, "OMFI:MDFL:SampleRate", "omfi:Rational", &[48_000u32.to_be_bytes(), 1u32.to_be_bytes()].concat());
    omf.w.set(mob, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &descriptor.to_be_bytes());
    mob
}

/// `units` at the rate of a slot without one.
fn time(units: i64) -> Tick {
    units_to_ticks(units, 25, 1)
}

/// The start in the file and the length of each clip, and `None` and the length of each gap, in units.
fn spans(items: &[CItem]) -> Vec<(Option<i64>, i64)> {
    let units = |t: Tick| t.0 / time(1).0;
    items
        .iter()
        .map(|item| match item {
            CItem::Clip(c) => (Some(units(c.start)), units(c.len)),
            other => (None, units(other.len())),
        })
        .collect()
}

#[test]
fn a_clip_is_read_through_the_effects_of_the_scopes_around_it() {
    let (items, report) = track(|omf| {
        let gap = omf.component(b"FILL");
        let first = clip(omf, 7);
        let input = reference(omf, 0, 1);
        let effect = gain(omf, input);
        let inner = nest(omf, &[first, effect]);
        let last = reference(omf, 0, 1);
        let outer = nest(omf, &[inner, last]);
        omf.sequence(&[gap, outer])
    });
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(spans(&items), [(None, 100), (Some(7), 100)]);
    assert!(matches!(&items[1], CItem::Clip(c) if c.gain == Some(Gain::Constant(0.5))), "{items:?}");
}

#[test]
fn a_scope_reference_counts_scopes_outwards_and_slots_back() {
    for (scope, slot, expected) in [(0, 1, 30), (0, 2, 20), (1, 1, 10), (1, 2, 5)] {
        let (items, report) = track(|omf| {
            let outer = [clip(omf, 5), clip(omf, 10)];
            let inner = [clip(omf, 20), clip(omf, 30), reference(omf, scope, slot)];
            let inner = nest(omf, &inner);
            nest(omf, &[outer[0], outer[1], inner])
        });
        assert!(!report.has_warnings(), "{report}");
        assert_eq!(spans(&items), [(Some(expected), 100)], "{scope} scopes, {slot} slots");
    }
    // the slot that is named can have references too: they count from that slot
    let (items, report) = track(|omf| {
        let slots = [clip(omf, 5), reference(omf, 0, 1), reference(omf, 0, 1)];
        nest(omf, &slots)
    });
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(spans(&items), [(Some(5), 100)]);
}

#[test]
fn a_scope_reference_that_leads_nowhere_is_a_gap_with_a_warning() {
    for (scope, slot) in [(0, 0), (0, 2), (1, 1), (u32::MAX, 1), (0, u32::MAX)] {
        let (items, report) = track(|omf| {
            let slots = [clip(omf, 5), reference(omf, scope, slot)];
            nest(omf, &slots)
        });
        assert_eq!(spans(&items), [(None, 100)]);
        assert!(report.has_warnings() && report.mentions("scope reference"), "{scope} scopes, {slot} slots: {report}");
    }
    // not in a scope, and in an empty one
    for build in [|omf: &mut Omf| reference(omf, 0, 1), |omf: &mut Omf| nest(omf, &[])] {
        let (items, report) = track(build);
        assert_eq!(spans(&items), [(None, 100)]);
        assert!(report.has_warnings(), "{report}");
    }
}

#[test]
fn a_scope_reference_with_a_missing_field_or_null_slot_is_a_gap() {
    for (relative_scope, relative_slot, null) in [(None, Some(1u32), false), (Some(0u32), None, false), (Some(0), Some(1), true)] {
        let (items, report) = track(|omf| {
            let first = if null { 0 } else { clip(omf, 5) };
            let last = omf.component(b"SREF");
            for (property, value) in [("OMFI:SREF:RelativeScope", relative_scope), ("OMFI:SREF:RelativeSlot", relative_slot)] {
                if let Some(value) = value {
                    omf.w.set(last, property, "omfi:UInt32", &value.to_be_bytes());
                }
            }
            omf.w.replace(last, "OMFI:CPNT:Length", &60u32.to_be_bytes());
            nest(omf, &[first, last])
        });
        assert_eq!(items, [CItem::Filler(time(60)), CItem::Filler(time(40))]);
        assert!(report.mentions("scope reference"), "{report}");
    }
}

/// A reference stands for the same time of the slot that it names. Only one at the start of its slot is
/// followed, so a later one does not play the start of the audio again.
#[test]
fn a_scope_reference_after_the_start_of_its_slot_is_a_gap_with_a_warning() {
    // the later reference is in the slot itself, or in a scope that starts later
    for scoped in [false, true] {
        let (items, report) = track(|omf| {
            let first = clip(omf, 5);
            let mut later = reference(omf, u32::from(scoped), 1);
            if scoped {
                later = nest(omf, &[later]);
            }
            let parts = [reference(omf, 0, 1), later];
            let sequence = omf.sequence(&parts);
            let scope = nest(omf, &[first, sequence]);
            // as long as both parts
            omf.w.replace(scope, "OMFI:CPNT:Length", &200u32.to_be_bytes());
            scope
        });
        assert_eq!(spans(&items), [(Some(5), 100), (None, 100)]);
        assert!(report.has_warnings() && report.mentions("scope reference"), "{report}");
    }
}

/// Rates whose edit unit is not a whole number of ticks. Two units are a tick more than twice one unit at the
/// first rate, and a tick less at the second.
const UNEVEN_RATES: [u32; 2] = [44_101, 44_056];

/// `omf` with a component of `class` that is `units` long.
fn of_length(omf: &mut Omf, class: &[u8; 4], units: u32) -> u32 {
    let component = omf.component(class);
    omf.w.replace(component, "OMFI:CPNT:Length", &units.to_be_bytes());
    component
}

/// The transition takes back both gaps, so the reference starts with its slot, also when the times of the parts are
/// rounded.
#[test]
fn rounded_times_do_not_move_a_scope_reference_from_the_start() {
    for rate in UNEVEN_RATES {
        assert_ne!(units_to_ticks(1, rate.into(), 1) + units_to_ticks(1, rate.into(), 1), units_to_ticks(2, rate.into(), 1));
        let (items, report) = track(|omf| {
            omf.rate = Some(rate);
            let first = clip(omf, 5);
            let parts = [of_length(omf, b"FILL", 1), of_length(omf, b"FILL", 1), of_length(omf, b"TRAN", 2), reference(omf, 0, 1)];
            let sequence = omf.sequence(&parts);
            nest(omf, &[first, sequence])
        });
        assert!(!report.has_warnings(), "{rate}: {report}");
        let starts: Vec<Tick> = items.iter().filter_map(|item| if let CItem::Clip(c) = item { Some(c.start) } else { None }).collect();
        assert_eq!(starts, [units_to_ticks(5, rate.into(), 1)], "{rate}");
    }
}

/// Where the length before a reference cannot be read, its start is not known, and it is a gap.
#[test]
fn a_scope_reference_with_an_unknown_start_is_a_gap_with_a_warning() {
    let (items, report) = track(|omf| {
        let first = clip(omf, 5);
        let gap = omf.component(b"FILL");
        omf.w.replace(gap, "OMFI:CPNT:Length", &[1]);
        let parts = [gap, reference(omf, 0, 1)];
        let sequence = omf.sequence(&parts);
        nest(omf, &[first, sequence])
    });
    assert!(items.iter().all(|item| matches!(item, CItem::Filler(_))), "{items:?}");
    assert_eq!(CItem::total(&items), i128::from(time(100).0));
    assert!(report.mentions("scope reference"), "{report}");
}

/// A clip of one unit from unit 1 of a master mob, whose clip can start at unit 1 of a second master mob. The last one
/// has two parts of a file, the second from unit 2. The clip plays one of them, and not a tick of the other.
#[test]
fn rounded_times_do_not_add_a_part_of_a_master_mob() {
    const SECOND: [u8; 12] = [5; 12];
    for rate in UNEVEN_RATES {
        for (chained, expected) in [(false, 11), (true, 50)] {
            let mut omf = Omf::new();
            omf.rate = Some(rate);
            let parts = [(10, 2), (50, 100)].map(|(start, units)| mob_use(&mut omf, &FILE, start, units));
            let sequence = omf.sequence(&parts);
            let through = mob_use(&mut omf, &SECOND, 1, 100);
            let first = omf.mob(b"MMOB", &MASTER, &[if chained { through } else { sequence }]);
            let second = omf.mob(b"MMOB", &SECOND, &[sequence]);
            let segment = master_use(&mut omf, 1, 1);
            let mobs = [file_mob(&mut omf), first, second, omf.composition(2, &[segment])];
            let mut report = Report::default();
            let doc = read(&omf.finish(&mobs), &mut report).unwrap();
            let times: Vec<(Tick, Tick)> = doc.compositions[0].tracks[0]
                .items
                .iter()
                .filter_map(|item| if let CItem::Clip(c) = item { Some((c.start, c.len)) } else { None })
                .collect();
            let units = |units| units_to_ticks(units, rate.into(), 1);
            assert_eq!(times, [(units(expected), units(1))], "{rate}, chained: {chained}: {report}");
        }
    }
}

#[test]
fn a_scope_is_as_long_as_it_says() {
    for (slots, expected) in [(2, vec![(Some(5), 100)]), (0, vec![(None, 100)])] {
        let (items, _) = track(|omf| {
            let clips: Vec<u32> = (0..slots).map(|_| clip(omf, 5)).collect();
            let sequence = omf.sequence(&clips);
            nest(omf, &[sequence])
        });
        assert_eq!(spans(&items), expected, "{slots} clips");
    }
}

/// Scopes that name one long list, stored once in the file, spend from the component budget for each slot.
#[test]
fn slots_of_scopes_spend_the_component_budget() {
    let mut omf = Omf::new();
    let fill = omf.component(b"FILL");
    let first = nest(&mut omf, &[fill; 65_535]);
    let mut scopes = vec![first];
    for _ in 0..16 {
        let id = omf.w.new_object();
        omf.w.share_values(id, first);
        scopes.push(id);
    }
    let composition = omf.composition(2, &scopes);
    let mut report = Report::default();
    let doc = read(&omf.finish(&[composition]), &mut report).unwrap();
    assert!(doc.compositions[0].tracks.len() < scopes.len());
    assert!(report.mentions("too large to import completely"), "{report}");
}

/// A composition that only a clip in a scope uses is not one of its own.
#[test]
fn a_composition_used_in_a_scope_is_not_imported_as_its_own() {
    let mut omf = Omf::new();
    let fill = omf.component(b"FILL");
    let used = omf.mob(b"CMOB", &FILE, &[fill]);
    let slots = [clip(&mut omf, 0), reference(&mut omf, 0, 1)];
    let scope = nest(&mut omf, &slots);
    let outer = omf.composition(2, &[scope]);
    let doc = read(&omf.finish(&[used, outer]), &mut Report::default()).unwrap();
    assert_eq!(doc.compositions.len(), 1);
}

/// A clip of a master mob whose slot holds a scope takes the source clip in the last slot of the scope,
/// or in the slot that the last one refers to.
#[test]
fn a_master_mob_with_a_scope_leads_to_its_file() {
    for (references, effect, sequence, expected) in [
        (&[][..], false, false, Some(6)),
        (&[1], false, false, Some(6)),
        (&[2], false, false, Some(5)),
        (&[2, 1], false, false, Some(5)),
        (&[0], false, false, None),
        (&[3], false, false, None),
        (&[], true, false, Some(6)),
        (&[2, 1], true, false, Some(5)),
        (&[1], false, true, Some(5)),
        (&[1], true, true, Some(5)),
    ] {
        let (start, report) = through_master(|omf| {
            let mut slots = vec![clip(omf, 5)];
            if !sequence {
                slots.push(clip(omf, 6));
            }
            for &slot in references {
                let input = reference(omf, 0, slot);
                slots.push(if effect { gain(omf, input) } else { input });
            }
            if effect && references.is_empty() {
                let input = slots.pop().unwrap();
                slots.push(gain(omf, input));
            }
            if sequence {
                let last = slots.last_mut().unwrap();
                *last = omf.sequence(&[*last]);
            }
            nest(omf, &slots)
        });
        assert_eq!(report.mentions("no source clip"), expected.is_none(), "{references:?}: {report}");
        assert_eq!(report.mentions("effect in a master mob"), effect, "{references:?}: {report}");
        assert_eq!(start, expected, "{references:?}");
    }
}

/// The start in the file, in units, of a clip of a master mob with the segment that `build` makes. `None` when
/// the clip was imported as a gap.
fn through_master(build: impl FnOnce(&mut Omf) -> u32) -> (Option<i64>, Report) {
    let (items, report) = uses_of_master(&[(0, 100)], build);
    // a slot of a master mob without a rate counts in samples
    let start = items.iter().find_map(|item| if let CItem::Clip(c) = item { Some(c.start.0 / units_to_ticks(1, 48_000, 1).0) } else { None });
    (start, report)
}

/// The master mob of [`uses_of_master`].
const MASTER: [u8; 12] = [3; 12];

/// A clip of `len` units from `start` of the master mob.
fn master_use(omf: &mut Omf, start: i32, len: u32) -> u32 {
    mob_use(omf, &MASTER, start, len)
}

/// A clip of `len` units from `start` of the mob `id`.
fn mob_use(omf: &mut Omf, id: &[u8; 12], start: i32, len: u32) -> u32 {
    let clip = omf.component(b"SCLP");
    omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", id);
    omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &1u32.to_be_bytes());
    omf.w.set(clip, "OMFI:SCLP:StartTime", "omfi:Position32", &start.to_be_bytes());
    omf.w.replace(clip, "OMFI:CPNT:Length", &len.to_be_bytes());
    clip
}

/// The items of a sequence of clips of one master mob with the segment that `build` makes. Each clip has its start in
/// the mob and its length, in units.
fn uses_of_master(uses: &[(i32, u32)], build: impl FnOnce(&mut Omf) -> u32) -> (Vec<CItem>, Report) {
    let mut omf = Omf::new();
    let segment = build(&mut omf);
    let master = omf.mob(b"MMOB", &MASTER, &[segment]);
    let clips: Vec<u32> = uses.iter().map(|&(start, len)| master_use(&mut omf, start, len)).collect();
    let sequence = omf.sequence(&clips);
    let composition = omf.composition(2, &[sequence]);
    let mobs = [file_mob(&mut omf), master, composition];
    let mut report = Report::default();
    let mut doc = read(&omf.finish(&mobs), &mut report).unwrap();
    (doc.compositions.remove(0).tracks.remove(0).items, report)
}

/// Samples in one unit of a composition.
const SAMPLES: u32 = 48_000 / 25;

/// A component of a master mob that is as long as `units` of a composition. A clip starts at `start` units of the file.
fn master_component(omf: &mut Omf, class: &[u8; 4], start: u32, units: u32) -> u32 {
    let component = if class == b"SCLP" { clip(omf, start * SAMPLES) } else { omf.component(class) };
    omf.w.replace(component, "OMFI:CPNT:Length", &(units * SAMPLES).to_be_bytes());
    component
}

/// A clip plays what the sequence in its master mob has at that time, and becomes several items when it goes on in the
/// next component there.
#[test]
fn a_clip_takes_its_part_of_a_sequence_in_a_master_mob() {
    // 0 to 100, 100 to 200 (a gap), 200 to 300, and 290 to 390 after the transition
    let sequence = |omf: &mut Omf| {
        let parts = [(b"SCLP", 1000, 100), (b"FILL", 0, 100), (b"SCLP", 3000, 100), (b"TRAN", 0, 10), (b"SCLP", 5000, 100)]
            .map(|(class, start, units)| master_component(omf, class, start, units));
        omf.sequence(&parts)
    };
    let nested = |omf: &mut Omf| {
        let gap = master_component(omf, b"FILL", 0, 100);
        let first = master_component(omf, b"SCLP", 1000, 100);
        let rest = [(b"SCLP", 3000, 100), (b"SCLP", 5000, 100)].map(|(class, start, units)| master_component(omf, class, start, units));
        let inner = omf.sequence(&rest);
        omf.w.replace(inner, "OMFI:CPNT:Length", &(200 * SAMPLES).to_be_bytes());
        let scope = nest(omf, &[inner]);
        omf.w.replace(scope, "OMFI:CPNT:Length", &(200 * SAMPLES).to_be_bytes());
        omf.sequence(&[first, gap, scope])
    };
    for (use_of_master, expected) in [
        ((0, 100), vec![(Some(1000), 100)]),
        ((40, 20), vec![(Some(1040), 20)]),
        ((99, 1), vec![(Some(1099), 1)]),
        ((100, 50), vec![(None, 50)]),
        ((200, 50), vec![(Some(3000), 50)]),
        ((250, 40), vec![(Some(3050), 40)]),
        ((90, 130), vec![(Some(1090), 10), (None, 100), (Some(3000), 20)]),
    ] {
        for (items, report) in [uses_of_master(&[use_of_master], sequence), uses_of_master(&[use_of_master], nested)] {
            assert_eq!(spans(&items), expected, "{use_of_master:?}: {report}");
            assert_eq!(report.mentions("no source clip"), expected.iter().any(|(start, _)| start.is_none()), "{use_of_master:?}: {report}");
        }
    }
    // the next component starts where the transition does, and the last one has no end, as in a slot without a sequence
    for (use_of_master, expected) in [((280, 20), vec![(Some(3080), 10), (Some(5000), 10)]), ((380, 50), vec![(Some(5090), 50)])] {
        assert_eq!(spans(&uses_of_master(&[use_of_master], sequence).0), expected, "{use_of_master:?}");
    }
    // later clips do not take what was found for an earlier one
    let uses = [(210, 10), (10, 10), (310, 10), (20, 10), (110, 10)];
    let (items, _) = uses_of_master(&uses, nested);
    assert_eq!(spans(&items), [(Some(3010), 10), (Some(1010), 10), (Some(5010), 10), (Some(1020), 10), (None, 10)]);
}

/// Each clip of a master mob with an effect is reported, also when its source clip is known from an earlier one.
#[test]
fn an_effect_in_a_master_mob_is_reported_for_each_clip() {
    let (items, report) = uses_of_master(&[(0, 100), (10, 90)], |omf| {
        let input = clip(omf, 0);
        gain(omf, input)
    });
    assert_eq!(spans(&items), [(Some(0), 100), (Some(10), 90)]);
    let counts: Vec<_> = report.warnings().filter(|entry| entry.message.contains("effect in a master mob")).map(|entry| entry.count).collect();
    assert_eq!(counts, [2]);
}

/// What follows a sequence in another one starts after the declared length of the first, in a composition as in a master
/// mob, also when its content is longer or shorter.
#[test]
fn a_nested_sequence_is_as_long_as_it_says() {
    for content in [40u32, 100, 200] {
        let build = |omf: &mut Omf| {
            let first = clip(omf, 5);
            let [gap, transition] = [b"FILL", b"TRAN"].map(|class| omf.component(class));
            omf.w.replace(gap, "OMFI:CPNT:Length", &content.to_be_bytes());
            let parts = [omf.sequence(&[gap]), transition, reference(omf, 0, 1)];
            let sequence = omf.sequence(&parts);
            nest(omf, &[first, sequence])
        };
        assert_eq!(through_master(build).0, Some(5), "{content} units");
        let (items, report) = track(build);
        let clips: Vec<_> = spans(&items).into_iter().filter(|(start, _)| start.is_some()).collect();
        assert_eq!(clips, [(Some(5), 100)], "{content} units: {report}");
    }
}

/// A sequence of 40 units with a clip of 100 is cut before the scope, the effect or the reference around it is filled up.
/// One whose length cannot be read is as long as its clip.
#[test]
fn a_sequence_in_another_component_is_as_long_as_it_says() {
    for (length, expected) in [(&40u32.to_be_bytes()[..], vec![(Some(5), 40), (None, 60)]), (&[1], vec![(Some(5), 100)])] {
        for around in ["scope", "effect", "reference"] {
            let (items, report) = track(|omf| {
                let long = clip(omf, 5);
                let sequence = omf.sequence(&[long]);
                omf.w.replace(sequence, "OMFI:CPNT:Length", length);
                match around {
                    "scope" => nest(omf, &[sequence]),
                    "effect" => gain(omf, sequence),
                    _ => {
                        let last = reference(omf, 0, 1);
                        nest(omf, &[sequence, last])
                    }
                }
            });
            assert!(!report.has_warnings(), "{around}: {report}");
            assert_eq!(spans(&items), expected, "{around}, length {length:?}");
        }
    }
}

/// A transition in a master mob is a cut. Each clip that plays at its time is reported, and the others are not.
#[test]
fn a_transition_in_a_master_mob_is_reported_where_a_clip_plays_it() {
    // the transition is from 80 to 100
    let sequence = |omf: &mut Omf| {
        let parts =
            [(b"SCLP", 1000, 100), (b"TRAN", 0, 20), (b"SCLP", 3000, 100)].map(|(class, start, units)| master_component(omf, class, start, units));
        omf.sequence(&parts)
    };
    // the same later by 100, inside a scope
    let nested = |omf: &mut Omf| {
        let gap = master_component(omf, b"FILL", 0, 100);
        let inner = sequence(omf);
        omf.w.replace(inner, "OMFI:CPNT:Length", &(180 * SAMPLES).to_be_bytes());
        let scope = nest(omf, &[inner]);
        omf.w.replace(scope, "OMFI:CPNT:Length", &(180 * SAMPLES).to_be_bytes());
        omf.sequence(&[gap, scope])
    };
    let counts = |report: &Report| -> Vec<_> {
        report.warnings().filter(|entry| entry.message.contains("transition in a master mob")).map(|entry| entry.count).collect()
    };
    for (start, len, expected, reported) in [
        (0, 80, vec![(Some(1000), 80)], false),
        (70, 20, vec![(Some(1070), 10), (Some(3000), 10)], true),
        (99, 10, vec![(Some(3019), 10)], true),
        (100, 10, vec![(Some(3020), 10)], false),
    ] {
        for (items, report) in [uses_of_master(&[(start, len)], sequence), uses_of_master(&[(start + 100, len)], nested)] {
            assert_eq!(spans(&items), expected, "{start}: {report}");
            assert_eq!(counts(&report), if reported { vec![1] } else { vec![] }, "{start}: {report}");
        }
    }
    // what an earlier clip found is kept, and each clip is still judged by its own start
    let (_, report) = uses_of_master(&[(100, 10), (85, 10), (90, 10), (110, 10)], sequence);
    assert_eq!(counts(&report), [2]);
    // an empty component between the transition and the clip does not hide it
    let (items, report) = uses_of_master(&[(90, 5), (100, 5)], |omf| {
        let parts = [(b"SCLP", 1000, 100), (b"TRAN", 0, 20), (b"FILL", 0, 0), (b"SCLP", 3000, 100)]
            .map(|(class, start, units)| master_component(omf, class, start, units));
        omf.sequence(&parts)
    });
    assert_eq!(spans(&items), [(Some(3010), 5), (Some(3020), 5)], "{report}");
    assert_eq!(counts(&report), [1]);
}

/// A reference in a master mob leads to the clip that it leads to in a composition.
#[test]
fn a_reference_in_a_master_mob_counts_scopes_outwards() {
    for (scope, slot, expected) in
        [(0, 1, Some(30)), (0, 2, Some(20)), (1, 1, Some(5)), (1, 2, Some(5)), (1, 3, None), (2, 1, None), (u32::MAX, 1, None)]
    {
        let build = |omf: &mut Omf| {
            let outer = [clip(omf, 5), reference(omf, 0, 1)];
            let inner = [clip(omf, 20), clip(omf, 30), reference(omf, scope, slot)];
            let inner = nest(omf, &inner);
            nest(omf, &[outer[0], outer[1], inner])
        };
        let (start, report) = through_master(build);
        assert_eq!(start, expected, "{scope} scopes, {slot} slots");
        assert_eq!(report.mentions("no source clip"), expected.is_none(), "{report}");
        assert_eq!(spans(&track(build).0), [(expected, 100)], "{scope} scopes, {slot} slots");
    }
}

/// A reference after the start of its slot stands for a later part of the slot that it names, in a master mob too.
#[test]
fn a_late_reference_in_a_master_mob_is_not_followed() {
    // what is before the reference, whether the reference is in a scope of its own, and the clip that is found
    for (before, scoped, expected) in [
        (&[][..], false, Some(5)),
        (&[], true, Some(5)),
        (&[b"FILL"], false, None),
        (&[b"FILL"], true, None),
        // the transition overlaps the whole gap, so the reference starts with the slot
        (&[b"FILL", b"TRAN"], false, Some(5)),
        (&[b"FILL", b"TRAN"], true, Some(5)),
    ] {
        let (start, report) = through_master(|omf| {
            let first = clip(omf, 5);
            let mut parts: Vec<u32> = before.iter().map(|class| omf.component(class)).collect();
            let late = reference(omf, u32::from(scoped), 1);
            parts.push(if scoped { nest(omf, &[late]) } else { late });
            let sequence = omf.sequence(&parts);
            nest(omf, &[first, sequence])
        });
        assert_eq!(start, expected, "{} before, scoped: {scoped}", before.len());
        assert_eq!(report.mentions("no source clip"), expected.is_none(), "{report}");
    }
}

/// Where the length before a reference cannot be read, its start is not known, and the search goes on after it.
#[test]
fn a_reference_with_an_unknown_start_in_a_master_mob_is_passed() {
    let (start, _) = through_master(|omf| {
        let first = clip(omf, 5);
        let gap = omf.component(b"FILL");
        omf.w.replace(gap, "OMFI:CPNT:Length", &[1]);
        let parts = [gap, reference(omf, 0, 1), clip(omf, 6)];
        let sequence = omf.sequence(&parts);
        nest(omf, &[first, sequence])
    });
    assert_eq!(start, Some(6));
}

/// An effect without a clip in it does not change what a master mob gives.
#[test]
fn an_effect_beside_the_clip_of_a_master_mob_is_not_reported() {
    for with_clip in [false, true] {
        let (start, report) = through_master(|omf| {
            let input = if with_clip { clip(omf, 5) } else { omf.component(b"FILL") };
            let parts = [gain(omf, input), clip(omf, 6)];
            omf.sequence(&parts)
        });
        assert_eq!(start, Some(if with_clip { 5 } else { 6 }));
        assert_eq!(report.mentions("effect in a master mob"), with_clip, "{report}");
    }
}

/// A gain that changes over time around several clips cannot be kept, and the clips are imported without it.
#[test]
fn a_changing_gain_on_several_clips_gives_a_warning() {
    let (mut items, _) = track(|omf| {
        let clips = [clip(omf, 5), clip(omf, 6)];
        omf.sequence(&clips)
    });
    let before = items.clone();
    let mut report = Report::default();
    let changing = Gain::Varying { linear: true, points: vec![(Tick::ZERO, 0.0), (time(100), 1.0)] };
    crate::model::apply_gain(&mut items, changing, &mut report);
    assert_eq!(items, before);
    assert!(report.has_warnings() && report.mentions("audio gain around several clips was not imported"), "{report}");
}

/// A clip with a gain keeps it in each part of a sequence in its master mob.
#[test]
fn a_gain_stays_on_each_part_of_a_clip() {
    let mut omf = Omf::new();
    let parts = [1000, 3000].map(|start| master_component(&mut omf, b"SCLP", start, 60));
    let sequence = omf.sequence(&parts);
    let master = omf.mob(b"MMOB", &MASTER, &[sequence]);
    let use_of_master = master_use(&mut omf, 0, 100);
    let effect = gain(&mut omf, use_of_master);
    let composition = omf.composition(2, &[effect]);
    let mobs = [file_mob(&mut omf), master, composition];
    let mut report = Report::default();
    let items = read(&omf.finish(&mobs), &mut report).unwrap().compositions.remove(0).tracks.remove(0).items;
    assert_eq!(spans(&items), [(Some(1000), 60), (Some(3000), 40)], "{report}");
    assert!(items.iter().all(|item| matches!(item, CItem::Clip(c) if c.gain == Some(Gain::Constant(0.5)))), "{items:?}");
}

/// A clip that goes through many parts of a master mob gets them all.
#[test]
fn a_long_sequence_in_a_master_mob_is_read_once() {
    const PARTS: u32 = 3_000;
    let (items, report) = uses_of_master(&[(0, PARTS)], |omf| {
        let parts: Vec<u32> = (0..PARTS).map(|n| master_component(omf, b"SCLP", n * 2, 1)).collect();
        omf.sequence(&parts)
    });
    assert!(!report.has_warnings(), "{report}");
    let expected: Vec<_> = (0..PARTS).map(|n| (Some(i64::from(n * 2)), 1)).collect();
    assert_eq!(spans(&items), expected);
}

/// A component whose content is shorter than it says has a gap at its end.
#[test]
fn a_short_component_in_a_master_mob_ends_with_a_gap() {
    for in_scope in [false, true] {
        let (items, _) = uses_of_master(&[(0, 200), (50, 60)], |omf| {
            let short = master_component(omf, b"SCLP", 1000, 40);
            let first = if in_scope { nest(omf, &[short]) } else { omf.sequence(&[short]) };
            omf.w.replace(first, "OMFI:CPNT:Length", &(100 * SAMPLES).to_be_bytes());
            let last = master_component(omf, b"SCLP", 3000, 100);
            omf.sequence(&[first, last])
        });
        let expected = [(Some(1000), 40), (None, 60), (Some(3000), 100), (None, 50), (Some(3000), 10)];
        assert_eq!(spans(&items), expected, "in a scope: {in_scope}");
    }
}

/// Each component ends where it says, also when the clip in it is longer and when nothing follows.
#[test]
fn a_component_in_a_longer_one_ends_with_a_gap_in_a_master_mob() {
    let with_length = |omf: &mut Omf, component: u32, units: u32| {
        omf.w.replace(component, "OMFI:CPNT:Length", &(units * SAMPLES).to_be_bytes());
        component
    };
    for class in [b"NEST", b"SEQU", b"EFFE"] {
        for last in [false, true] {
            let (items, _) = uses_of_master(&[(0, 100), (50, 20)], |omf| {
                let long = master_component(omf, b"SCLP", 1000, 100);
                let inner = match class {
                    b"NEST" => nest(omf, &[long]),
                    b"SEQU" => omf.sequence(&[long]),
                    _ => gain(omf, long),
                };
                let inner = with_length(omf, inner, 40);
                let outer = nest(omf, &[inner]);
                let outer = with_length(omf, outer, 100);
                if last {
                    return outer;
                }
                let next = master_component(omf, b"SCLP", 3000, 100);
                omf.sequence(&[outer, next])
            });
            assert_eq!(spans(&items), [(Some(1000), 40), (None, 60), (None, 20)], "{class:?}, last: {last}");
        }
    }
}

#[test]
fn a_gain_on_a_scope_with_several_clips_is_on_each_of_them() {
    let (items, report) = track(|omf| {
        let clips = [clip(omf, 5), clip(omf, 6)];
        let sequence = omf.sequence(&clips);
        let input = reference(omf, 0, 1);
        let effect = gain(omf, input);
        for component in [sequence, input, effect] {
            omf.w.replace(component, "OMFI:CPNT:Length", &200u32.to_be_bytes());
        }
        let scope = nest(omf, &[sequence, effect]);
        omf.w.replace(scope, "OMFI:CPNT:Length", &200u32.to_be_bytes());
        scope
    });
    assert_eq!(spans(&items), [(Some(5), 100), (Some(6), 100)]);
    assert!(!report.has_warnings(), "{report}");
    assert!(items.iter().all(|item| matches!(item, CItem::Clip(c) if c.gain == Some(Gain::Constant(0.5)))), "{items:?}");
}

#[test]
fn an_effect_sets_the_position_of_the_next_clip() {
    let (items, report) = track(|omf| {
        let first = clip(omf, 5);
        let effect = gain(omf, first);
        omf.w.replace(effect, "OMFI:CPNT:Length", &50u32.to_be_bytes());
        let last = clip(omf, 6);
        omf.w.replace(last, "OMFI:CPNT:Length", &50u32.to_be_bytes());
        omf.sequence(&[effect, last])
    });
    assert!(!report.has_warnings(), "{report}");
    assert!(matches!(&items[..], [_, CItem::Clip(c)] if c.start == time(6)));
    assert_eq!(CItem::total(&items[..1]), i128::from(time(50).0));
}

/// Components whose length cannot be read are as long as what is in them.
#[test]
fn a_length_that_cannot_be_read_does_not_cut_the_audio() {
    let (items, _) = track(|omf| {
        let first = clip(omf, 5);
        let input = reference(omf, 0, 1);
        let effect = gain(omf, input);
        let scope = nest(omf, &[first, effect]);
        for component in [input, effect, scope] {
            omf.w.replace(component, "OMFI:CPNT:Length", &[1]);
        }
        scope
    });
    assert_eq!(spans(&items), [(Some(5), 100)]);
}

/// The gap that fills an effect up does not take the gain from its clip, and a gap needs no gain.
#[test]
fn a_gain_ignores_gaps() {
    for class in [b"SCLP", b"FILL"] {
        let (items, report) = track(|omf| {
            let input = if class == b"SCLP" { clip(omf, 5) } else { omf.component(class) };
            omf.w.replace(input, "OMFI:CPNT:Length", &60u32.to_be_bytes());
            gain(omf, input)
        });
        assert!(!report.has_warnings(), "{report}");
        assert_eq!(CItem::total(&items), i128::from(time(100).0));
        let gain = items.iter().find_map(|item| if let CItem::Clip(c) = item { c.gain.clone() } else { None });
        assert_eq!(gain, (class == b"SCLP").then_some(Gain::Constant(0.5)));
    }
}

#[test]
fn nested_constant_gains_multiply() {
    let (items, report) = track(|omf| {
        let input = clip(omf, 5);
        let inner = gain(omf, input);
        gain(omf, inner)
    });
    assert!(!report.has_warnings(), "{report}");
    assert!(matches!(&items[..], [CItem::Clip(c)] if c.gain == Some(Gain::Constant(0.25))), "{items:?}");
}

#[test]
fn a_gain_without_a_readable_amplitude_is_bypassed() {
    for amplitude in [None, Some(&[0; 8][..])] {
        let (items, report) = track(|omf| {
            let input = clip(omf, 5);
            gain_with_amplitude(omf, input, amplitude)
        });
        assert!(matches!(&items[..], [CItem::Clip(c)] if c.gain.is_none()), "{items:?}");
        assert!(report.mentions("audio gain with an unreadable or missing amplitude was bypassed"), "{report}");
    }
}

#[test]
fn a_component_that_is_dropped_gives_a_warning() {
    for (class, message) in [(b"SEQU", "nested too deeply"), (b"SLCT", "unsupported OMF component"), (b"EFFE", "without an input")] {
        let (items, report) = track(|omf| {
            if class == b"SEQU" {
                let first = clip(omf, 5);
                return (0..40).fold(first, |inner, _| omf.sequence(&[inner]));
            }
            omf.component(class)
        });
        assert_eq!(spans(&items), [(None, 100)]);
        assert!(report.warnings().any(|entry| entry.message.contains(message)), "{report}");
    }
}
