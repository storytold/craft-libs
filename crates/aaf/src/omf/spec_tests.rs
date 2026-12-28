//! Files with structures of the specification that this crate's writer never writes.

use craft_timeline::FrameRate;

use super::bento::Writer;
use super::{NO_TIMECODE, read};
use crate::model::{CItem, Composition, Gain};
use crate::{Report, omf::write, testdoc};

const FADES: &str = "clip fades were not imported";
const GAIN_AROUND_SEVERAL: &str = "audio gain around more than one clip or gap was not imported";
const MASTER: [u8; 12] = [2; 12];
const FILE: [u8; 12] = [1; 12];
/// The length of every component built here, in samples.
const LEN: i32 = 48_000;

/// An OMF file being built: one composition, whose clips are of one master mob.
struct File {
    w: Writer,
    sound: u32,
    timecode: u32,
}

impl File {
    fn new() -> File {
        let mut w = Writer::new();
        let [sound, timecode] = [b"omfi:data:Sound\0".as_slice(), b"omfi:data:Timecode\0"].map(|name| {
            let kind = w.new_object();
            w.set(kind, "OMFI:DDEF:DataKindID", "omfi:UniqueName", name);
            kind
        });
        File { w, sound, timecode }
    }

    fn object(&mut self, class: &[u8; 4]) -> u32 {
        let o = self.w.new_object();
        self.w.set(o, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
        o
    }
    fn number(&mut self, o: u32, property: &str, value: i32) {
        self.w.set(o, property, "omfi:Int32", &value.to_be_bytes());
    }
    fn rational(&mut self, o: u32, property: &str, (n, d): (i32, i32)) {
        self.w.set(o, property, "omfi:Rational", &[n.to_be_bytes(), d.to_be_bytes()].concat());
    }
    fn reference(&mut self, o: u32, property: &str, target: u32) {
        self.w.set(o, property, "omfi:ObjRef", &target.to_be_bytes());
    }
    fn references(&mut self, o: u32, property: &str, targets: &[u32]) {
        let mut value = (targets.len() as u16).to_be_bytes().to_vec();
        value.extend(targets.iter().flat_map(|t| t.to_be_bytes()));
        self.w.set(o, property, "omfi:ObjRefArray", &value);
    }

    fn component(&mut self, class: &[u8; 4], kind: u32) -> u32 {
        let o = self.object(class);
        self.reference(o, "OMFI:CPNT:DataKind", kind);
        self.number(o, "OMFI:CPNT:Length", LEN);
        o
    }
    fn sequence(&mut self, kind: u32, components: &[u32]) -> u32 {
        let o = self.component(b"SEQU", kind);
        self.references(o, "OMFI:SEQU:Components", components);
        o
    }
    fn clip(&mut self) -> u32 {
        self.clip_of(MASTER)
    }
    fn clip_of(&mut self, mob: [u8; 12]) -> u32 {
        let o = self.component(b"SCLP", self.sound);
        self.w.set(o, "OMFI:SCLP:SourceID", "omfi:UID", &mob);
        self.number(o, "OMFI:SCLP:SourceTrackID", 1);
        o
    }
    fn timecode(&mut self, start: i32) -> u32 {
        self.timecode_of(start, 24, true)
    }
    fn timecode_of(&mut self, start: i32, fps: u16, drop: bool) -> u32 {
        let o = self.component(b"TCCP", self.timecode);
        self.number(o, "OMFI:TCCP:Start", start);
        self.w.set(o, "OMFI:TCCP:FPS", "omfi:UInt16", &fps.to_be_bytes());
        self.w.set(o, "OMFI:TCCP:Drop", "omfi:Boolean", &[drop.into()]);
        o
    }

    fn constant(&mut self, amplitude: (i32, i32)) -> u32 {
        let o = self.component(b"CVAL", self.sound);
        self.rational(o, "OMFI:CVAL:Value", amplitude);
        o
    }
    /// A level that rises from silence to `end` over the whole component.
    fn ramp(&mut self, end: (i32, i32)) -> u32 {
        let points = [((0, 1), (0, 1)), ((1, 1), end)].map(|(time, value)| {
            let p = self.object(b"CTLP");
            self.rational(p, "OMFI:CTLP:Time", time);
            self.rational(p, "OMFI:CTLP:Value", value);
            p
        });
        let o = self.component(b"VVAL", self.sound);
        self.references(o, "OMFI:VVAL:PointList", &points);
        o
    }
    fn gain(&mut self, level: u32, input: u32) -> u32 {
        let kind = self.object(b"EDEF");
        self.w.set(kind, "OMFI:EDEF:EffectID", "omfi:UniqueName", b"omfi:effect:MonoAudioGain\0");
        let slots = [(-1, input), (1, level)].map(|(id, value)| {
            let slot = self.object(b"ESLT");
            self.number(slot, "OMFI:ESLT:ArgID", id);
            self.reference(slot, "OMFI:ESLT:ArgValue", value);
            slot
        });
        let o = self.component(b"EFFE", self.sound);
        self.reference(o, "OMFI:EFFE:EffectKind", kind);
        self.references(o, "OMFI:EFFE:EffectSlots", &slots);
        o
    }

    fn slot(&mut self, rate: (i32, i32), segment: u32) -> u32 {
        let o = self.object(b"MSLT");
        self.rational(o, "OMFI:MSLT:EditRate", rate);
        self.reference(o, "OMFI:MSLT:Segment", segment);
        o
    }
    /// A mob of `class` with `segment` as its only track.
    fn mob(&mut self, class: &[u8; 4], id: [u8; 12], segment: u32) -> u32 {
        let track = self.object(b"TRKD");
        self.number(track, "OMFI:TRKD:TrackID", 1);
        let slot = self.slot((48_000, 1), segment);
        self.reference(slot, "OMFI:MSLT:TrackDesc", track);
        let o = self.object(class);
        self.w.set(o, "OMFI:MOBJ:MobID", "omfi:UID", &id);
        self.references(o, "OMFI:MOBJ:Slots", &[slot]);
        o
    }
    /// The master mob that the clips name, and its file.
    fn source(&mut self) -> [u32; 2] {
        let fill = self.component(b"FILL", self.sound);
        let file = self.mob(b"SMOB", FILE, fill);
        let descriptor = self.object(b"WAVD");
        self.rational(descriptor, "OMFI:MDFL:SampleRate", (48_000, 1));
        self.number(descriptor, "OMFI:MDFL:Length", LEN);
        self.reference(file, "OMFI:SMOB:MediaDescription", descriptor);
        let clip = self.clip_of(FILE);
        [self.mob(b"MMOB", MASTER, clip), file]
    }

    /// Reads the file back with `segment` as its sound track and, if any, `timecode` at 24 fps.
    fn read(mut self, segment: u32, timecode: Option<u32>, default_fade: i32) -> (Composition, Report) {
        let mut slots = vec![self.slot((48_000, 1), segment)];
        slots.extend(timecode.map(|t| self.slot((24, 1), t)));
        self.read_slots(&slots, default_fade)
    }

    fn read_slots(mut self, slots: &[u32], default_fade: i32) -> (Composition, Report) {
        let composition = self.object(b"CMOB");
        self.references(composition, "OMFI:MOBJ:Slots", slots);
        self.number(composition, "OMFI:CMOB:DefFadeLength", default_fade);
        let [master, file] = self.source();
        let head = self.object(b"HEAD");
        self.references(head, "OMFI:HEAD:Mobs", &[composition, master, file]);
        let mut report = Report::default();
        let mut doc = read(&self.w.finish(), &mut report).unwrap();
        (doc.compositions.remove(0), report)
    }
}

/// The gain of the only clip of the only track.
fn only_gain(composition: &Composition) -> Option<Gain> {
    match composition.tracks[0].items.as_slice() {
        [CItem::Clip(clip)] => clip.gain.clone(),
        items => panic!("{items:?}"),
    }
}

/// `File::ramp` as it is read.
fn read_ramp(end: f64) -> Gain {
    Gain::Varying { linear: true, points: vec![(craft_timeline::Tick::ZERO, 0.0), (FrameRate::new(48_000, 1).tick_of(LEN as i64), end)] }
}

#[test]
fn nested_gains_are_multiplied() {
    type Level = fn(&mut File) -> u32;
    let half: Level = |f| f.constant((1, 2));
    let quarter: Level = |f| f.constant((1, 4));
    let ramp: Level = |f| f.ramp((1, 1));
    for (inner, outer, expected, combined) in [
        (half, quarter, Gain::Constant(0.125), true),
        (ramp, half, read_ramp(0.5), true),
        (half, ramp, read_ramp(0.5), true),
        // The product of two ramps isn't a ramp, so the inner one stays.
        (ramp, |f| f.ramp((1, 2)), read_ramp(1.0), false),
    ] {
        let mut f = File::new();
        let (clip, inner_level, outer_level) = (f.clip(), inner(&mut f), outer(&mut f));
        let inner_gain = f.gain(inner_level, clip);
        let outer_gain = f.gain(outer_level, inner_gain);
        let (composition, report) = f.read(outer_gain, None, 0);
        assert_eq!(only_gain(&composition), Some(expected));
        assert_eq!(report.mentions("could not be combined"), !combined, "{report}");
    }
}

#[test]
fn a_gain_around_several_components_is_reported() {
    // A gain around gaps alone changes nothing.
    for (clips, gaps, reported) in [(0, 1, false), (0, 2, false), (1, 0, false), (1, 1, true), (2, 0, true)] {
        let mut f = File::new();
        let mut components: Vec<u32> = (0..clips).map(|_| f.clip()).collect();
        components.extend((0..gaps).map(|_| f.component(b"FILL", f.sound)));
        let (sequence, level) = (f.sequence(f.sound, &components), f.constant((1, 2)));
        let gain = f.gain(level, sequence);
        let (composition, report) = f.read(gain, None, 0);
        assert_eq!(composition.tracks[0].items.len(), components.len());
        assert_eq!(report.mentions(GAIN_AROUND_SEVERAL), reported, "{clips} clips, {gaps} gaps: {report}");
    }
}

#[test]
fn a_gain_without_a_readable_level_is_reported() {
    let mut f = File::new();
    let (clip, level) = (f.clip(), f.constant((1, 0)));
    let gain = f.gain(level, clip);
    let (composition, report) = f.read(gain, None, 0);
    assert_eq!(only_gain(&composition), None);
    assert!(report.mentions("unreadable or missing amplitude"), "{report}");
}

#[test]
fn clip_fades_are_reported() {
    for (fade_in, fade_out, default, reported) in [(0, 0, 0, false), (480, 0, 0, true), (0, 480, 0, true), (0, 0, 480, true)] {
        let mut f = File::new();
        let clip = f.clip();
        f.number(clip, "OMFI:SCLP:FadeInLength", fade_in);
        f.number(clip, "OMFI:SCLP:FadeOutLength", fade_out);
        let (_, report) = f.read(clip, None, default);
        assert_eq!(report.mentions(FADES), reported, "{fade_in} {fade_out} {default}");
    }
}

#[test]
fn a_fade_of_type_none_is_not_reported() {
    for (length, kind) in [("OMFI:SCLP:FadeInLength", "OMFI:SCLP:FadeInType"), ("OMFI:SCLP:FadeOutLength", "OMFI:SCLP:FadeOutType")] {
        for (none, reported) in [(0, false), (1, true)] {
            let mut f = File::new();
            let clip = f.clip();
            f.number(clip, length, 480);
            f.number(clip, kind, none);
            let (_, report) = f.read(clip, None, 0);
            assert_eq!(report.mentions(FADES), reported, "{kind} {none}");
        }
    }
}

#[test]
fn a_timecode_is_found_inside_sequences() {
    for depth in 0..3 {
        let mut f = File::new();
        let (clip, mut segment) = (f.clip(), f.timecode(86_400));
        for _ in 0..depth {
            segment = f.sequence(f.timecode, &[segment]);
        }
        let (composition, report) = f.read(clip, Some(segment), 0);
        assert_eq!((composition.rate, composition.start_tc, composition.drop), (FrameRate::new(24, 1), 86_400, true), "{depth} deep");
        assert!(!report.mentions(NO_TIMECODE));
    }
}

#[test]
fn a_gap_before_the_timecode_moves_the_start_back() {
    let mut f = File::new();
    let (clip, gap, timecode) = (f.clip(), f.component(b"FILL", f.timecode), f.timecode(86_400));
    let segment = f.sequence(f.timecode, &[gap, timecode]);
    let (composition, _) = f.read(clip, Some(segment), 0);
    assert_eq!(composition.start_tc, 86_400 - i64::from(LEN));
}

#[test]
fn a_timecode_after_a_component_that_is_not_in_the_file_does_not_count() {
    let mut f = File::new();
    let (clip, timecode) = (f.clip(), f.timecode(86_400));
    let segment = f.sequence(f.timecode, &[u32::MAX, timecode]);
    let (composition, report) = f.read(clip, Some(segment), 0);
    assert_eq!(composition.start_tc, 0);
    assert!(report.mentions(NO_TIMECODE) && report.mentions("does not list"), "{report}");
}

/// `LEN` samples of nothing, then a timecode from `start` at 24 fps, in a slot at the sample rate.
fn start_in_a_slot_of_samples(start: i32) -> (FrameRate, i64) {
    start_in_a_slot_of_samples_at(start, 24, false)
}

fn start_in_a_slot_of_samples_at(start: i32, fps: u16, drop: bool) -> (FrameRate, i64) {
    let mut f = File::new();
    let (clip, gap, timecode) = (f.clip(), f.component(b"FILL", f.timecode), f.timecode_of(start, fps, drop));
    let segment = f.sequence(f.timecode, &[gap, timecode]);
    let slots = [f.slot((48_000, 1), clip), f.slot((48_000, 1), segment)];
    let (composition, _) = f.read_slots(&slots, 0);
    (composition.rate, composition.start_tc)
}

#[test]
fn a_gap_in_samples_moves_the_start_back_by_its_frames() {
    let gap = i64::from(LEN) * 24 / 48_000;
    assert!(gap > 0);
    assert_eq!(start_in_a_slot_of_samples(86_400), (FrameRate::new(24, 1), 86_400 - gap));
}

#[test]
fn a_gap_longer_than_the_start_starts_at_zero() {
    assert_eq!(start_in_a_slot_of_samples(0), (FrameRate::new(24, 1), 0));
}

#[test]
fn drop_frame_timecode_in_a_slot_of_samples_has_the_ntsc_rate() {
    for (fps, drop, rate) in [
        (30, true, FrameRate::FPS_29_97),
        (60, true, FrameRate::FPS_59_94),
        (30, false, FrameRate::FPS_30),
        (60, false, FrameRate::FPS_60),
        (25, true, FrameRate::FPS_25),
    ] {
        let gap = rate.frame_at(FrameRate::new(48_000, 1).tick_of(LEN.into()));
        assert_eq!(start_in_a_slot_of_samples_at(100_000, fps, drop), (rate, 100_000 - gap), "{fps} fps, drop {drop}");
    }
}

/// A segment whose search spends all the work allowed.
fn long(f: &mut File) -> u32 {
    let fill = f.component(b"FILL", f.timecode);
    let fills = f.sequence(f.timecode, &[fill; 60_000]);
    f.sequence(f.timecode, &[fills; 50])
}

/// A timecode too many sequences deep.
fn nested(f: &mut File) -> u32 {
    let timecode = f.timecode(1);
    (0..40).fold(timecode, |segment, _| f.sequence(f.timecode, &[segment]))
}

#[test]
fn a_timecode_search_has_a_limit_and_keeps_the_sound() {
    let wide = |f: &mut File| {
        let timecode = f.timecode(1);
        f.sequence(f.timecode, &[timecode; 60_000])
    };
    // The first slots of `wide` give the timecode before the limit.
    for (search, slots, found) in [(long as fn(&mut File) -> u32, 1, false), (wide, 60_000, true), (nested, 1, false)] {
        let mut f = File::new();
        let (clip, segment) = (f.clip(), search(&mut f));
        let mut slots = vec![f.slot((24, 1), segment); slots];
        slots.push(f.slot((48_000, 1), clip));
        let (composition, report) = f.read_slots(&slots, 0);
        assert!(matches!(composition.tracks[0].items[..], [CItem::Clip(_)]), "{report}");
        assert_eq!(composition.start_tc, i64::from(found));
        assert!(report.mentions("too large to search") != found && !report.mentions(NO_TIMECODE), "{report}");
    }
}

#[test]
fn a_slot_too_large_to_search_is_not_reported_when_another_gives_the_timecode() {
    for (search, found_first) in [(long as fn(&mut File) -> u32, true), (long, false), (nested, true), (nested, false)] {
        let mut f = File::new();
        let (timecode, large) = (f.timecode(86_400), search(&mut f));
        let mut slots = [f.slot((24, 1), timecode), f.slot((30, 1), large)];
        if !found_first {
            slots.reverse();
        }
        let (composition, report) = f.read_slots(&slots, 0);
        assert_eq!((composition.rate, composition.start_tc), (FrameRate::new(24, 1), 86_400));
        assert!(!report.has_warnings() && !report.mentions(NO_TIMECODE), "{report}");
    }
}

#[test]
fn a_composition_without_timecode_is_reported() {
    // An empty timecode slot, at 24 fps here, still gives the frame rate.
    for (with_empty_slot, rate) in [(false, FrameRate::FPS_25), (true, FrameRate::new(24, 1))] {
        let mut f = File::new();
        let (clip, gap) = (f.clip(), f.component(b"FILL", f.timecode));
        let (composition, report) = f.read(clip, with_empty_slot.then_some(gap), 0);
        assert_eq!((composition.rate, composition.start_tc), (rate, 0));
        assert!(report.mentions(NO_TIMECODE) && !report.has_warnings(), "{report}");
    }

    let mut report = Report::default();
    read(&write(&testdoc::sound_only(None), &testdoc::IDENTITY, &mut report).unwrap(), &mut report).unwrap();
    assert!(!report.mentions(NO_TIMECODE), "the writer writes one");
}
