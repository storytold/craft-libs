//! Structural checks of written OMF files: the Bento label and TOC, and the required properties of
//! the OMF Interchange 2.0 classes written.

use std::collections::HashMap;

use super::bento::{self, Container};
use super::write::rational;
use super::*;
use crate::model::{CClip, CItem, Source};
use crate::testdoc::{IDENTITY, sound_only};

/// Every object of a class written has the properties the specification requires of it.
fn assert_required_properties(c: &Container<'_>, by_class: &HashMap<String, Vec<u32>>) {
    let required: &[(&str, &[&str])] = &[
        (
            "HEAD",
            &[
                "OMFI:HEAD:ByteOrder",
                "OMFI:HEAD:LastModified",
                "OMFI:HEAD:Version",
                "OMFI:HEAD:Mobs",
                "OMFI:HEAD:MediaData",
                "OMFI:HEAD:DefinitionObjects",
            ],
        ),
        ("CMOB", &["OMFI:MOBJ:MobID", "OMFI:MOBJ:Slots", "OMFI:MOBJ:LastModified", "OMFI:MOBJ:CreationTime"]),
        ("MMOB", &["OMFI:MOBJ:MobID", "OMFI:MOBJ:Slots", "OMFI:MOBJ:LastModified", "OMFI:MOBJ:CreationTime"]),
        ("SMOB", &["OMFI:MOBJ:MobID", "OMFI:MOBJ:Slots", "OMFI:SMOB:MediaDescription"]),
        ("MSLT", &["OMFI:MSLT:Segment", "OMFI:MSLT:EditRate", "OMFI:MSLT:TrackDesc"]),
        ("TRKD", &["OMFI:TRKD:Origin", "OMFI:TRKD:TrackID"]),
        ("SEQU", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:SEQU:Components"]),
        ("SCLP", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:SCLP:SourceID", "OMFI:SCLP:SourceTrackID", "OMFI:SCLP:StartTime"]),
        ("FILL", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length"]),
        ("TRAN", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:TRAN:CutPoint", "OMFI:TRAN:Effect"]),
        ("EFFE", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:EFFE:EffectKind"]),
        ("ESLT", &["OMFI:ESLT:ArgID", "OMFI:ESLT:ArgValue"]),
        ("CVAL", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:CVAL:Value"]),
        ("EDEF", &["OMFI:EDEF:EffectID"]),
        ("DDEF", &["OMFI:DDEF:DataKindID"]),
        ("TCCP", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:TCCP:Start", "OMFI:TCCP:FPS", "OMFI:TCCP:Drop"]),
        ("WAVD", &["OMFI:MDFL:IsOMFI", "OMFI:MDFL:SampleRate", "OMFI:MDFL:Length", "OMFI:WAVD:Summary"]),
        ("WAVE", &["OMFI:MDAT:MobID", "OMFI:WAVE:Data"]),
        ("IDNT", &["OMFI:IDNT:CompanyName", "OMFI:IDNT:ProductName"]),
    ];
    for (k, props) in required {
        let Some(objs) = by_class.get(*k) else {
            assert_eq!(*k, "FILL", "no {k} object");
            continue;
        };
        for &o in objs {
            for prop in *props {
                assert!(c.get(o, prop).is_some(), "{k} {o} lacks {prop}");
            }
        }
    }
}

#[test]
fn written_files_have_the_required_structure() {
    let mut report = Report::default();
    let bytes = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    // label
    let l = &bytes[bytes.len() - bento::LABEL_SIZE..];
    assert_eq!(&l[..8], &bento::MAGIC);
    assert_eq!(u16::from_be_bytes([l[12], l[13]]), 1, "Bento major version");
    let c = Container::open(&bytes).unwrap();
    let class = |o: u32| c.get(o, "OMFI:OOBJ:ObjClass").map(|v| String::from_utf8_lossy(&v).to_string());
    let mut by_class: HashMap<String, Vec<u32>> = HashMap::new();
    for &o in c.objects.keys() {
        if let Some(k) = class(o) {
            by_class.entry(k).or_default().push(o);
        }
    }
    assert_required_properties(&c, &by_class);
    assert_eq!(by_class["HEAD"].len(), 1);
    assert_eq!(by_class["CMOB"].len(), 1);
    let head = by_class["HEAD"][0];
    assert_eq!(c.get(head, "OMFI:HEAD:Version"), Some(vec![2, 0]));
    assert_eq!(c.get(head, "OMFI:HEAD:ByteOrder"), Some(b"MM".to_vec()));
    // object references resolve to objects of the right class
    let refs = |o: u32, p: &str| -> Vec<u32> {
        let v = c.get(o, p).unwrap();
        let n = u16::from_be_bytes([v[0], v[1]]) as usize;
        v[2..].as_chunks::<4>().0.iter().take(n).map(|k| c.resolve(o, u32::from_be_bytes([k[0], k[1], k[2], k[3]]))).collect()
    };
    let one = |o: u32, p: &str| -> u32 { c.resolve(o, u32::from_be_bytes(c.get(o, p).unwrap()[..4].try_into().unwrap())) };
    for m in refs(head, "OMFI:HEAD:Mobs") {
        assert!(matches!(class(m).as_deref(), Some("CMOB" | "MMOB" | "SMOB")));
        for s in refs(m, "OMFI:MOBJ:Slots") {
            assert_eq!(class(s).as_deref(), Some("MSLT"));
            assert_eq!(class(one(s, "OMFI:MSLT:TrackDesc")).as_deref(), Some("TRKD"));
        }
    }
    // embedded media: WAVE data is a WAVE file of the file mob it names
    for w in &by_class["WAVE"] {
        let data = c.get(*w, "OMFI:WAVE:Data").unwrap();
        let (pcm, ch, sr, bits) = crate::pcm::parse_wav(&data).unwrap();
        assert_eq!((pcm.len(), ch, sr, bits), (480 * 4, 2, 48_000, 16));
        let id = c.get(*w, "OMFI:MDAT:MobID").unwrap();
        assert!(by_class["SMOB"].iter().any(|s| c.get(*s, "OMFI:MOBJ:MobID") == Some(id.clone())));
    }
    // the composition's sound sequence: clip, transition, gain effect around a clip
    let cm = by_class["CMOB"][0];
    let slots = refs(cm, "OMFI:MOBJ:Slots");
    assert_eq!(class(one(slots[0], "OMFI:MSLT:Segment")).as_deref(), Some("TCCP"));
    let seq = one(slots[1], "OMFI:MSLT:Segment");
    let comps = refs(seq, "OMFI:SEQU:Components");
    let classes: Vec<String> = comps.iter().map(|&o| class(o).unwrap()).collect();
    assert_eq!(classes, vec!["EFFE", "TRAN", "SCLP"]);
    let len = |o: u32| i32::from_be_bytes(c.get(o, "OMFI:CPNT:Length").unwrap()[..4].try_into().unwrap()) as i64;
    let samples = |f: i64| f * 48_000 / 25;
    assert_eq!(len(comps[0]), samples(55));
    assert_eq!(len(comps[1]), samples(10));
    assert_eq!(len(comps[2]), samples(55));
    assert_eq!(len(seq), samples(100));
    assert_eq!(c.get(one(comps[0], "OMFI:EFFE:EffectKind"), "OMFI:EDEF:EffectID"), Some(b"omfi:effect:MonoAudioGain\0".to_vec()));
}

/// "S" with its sound slots at 25 fps and one clip of a linked WAVE file at each of `rates`.
fn picture_clocked_sound<const N: usize>(rates: [u32; N]) -> Vec<u8> {
    let mut doc = sound_only(None);
    doc.sources =
        rates.iter().enumerate().map(|(i, &sample_rate)| Source { key: format!("item:{i}"), sample_rate, ..doc.sources[0].clone() }).collect();
    let comp = &mut doc.compositions[0];
    comp.sample_rate = 25;
    let Some(CItem::Clip(clip)) = comp.tracks[0].items.first().cloned() else { panic!("a clip first") };
    comp.tracks[0].items = (0..N).map(|source| CItem::Clip(CClip { source, ..clip.clone() })).collect();
    write(&doc, &IDENTITY, &mut Report::default()).unwrap()
}

/// `bytes` with every `from` replaced by `to`, which is as long.
fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut out = bytes.to_vec();
    let found: Vec<usize> = bytes.windows(from.len()).enumerate().filter(|(_, w)| *w == from).map(|(at, _)| at).collect();
    assert!(!found.is_empty());
    for at in found {
        out[at..at + to.len()].copy_from_slice(to);
    }
    out
}

/// `bytes` without the WAVE format chunks that state `rate`.
fn headless(bytes: &[u8], rate: u32) -> Vec<u8> {
    replaced(bytes, &wave_format(rate), &[0; 16])
}

/// The start of a stereo WAVE format chunk, up to its sample rate.
fn wave_format(rate: u32) -> Vec<u8> {
    [&b"fmt "[..], &16u32.to_le_bytes(), &1u16.to_le_bytes(), &2u16.to_le_bytes(), &rate.to_le_bytes()].concat()
}

/// The sample rate read for "S", and whether the report calls it assumed.
fn sample_rate_read(bytes: &[u8]) -> (u32, bool) {
    let mut report = Report::default();
    let doc = read(bytes, &mut report).unwrap();
    (doc.compositions[0].sample_rate, report.mentions("48 kHz assumed"))
}

#[test]
fn sound_slots_at_the_picture_rate_take_the_sample_rate_their_media_share() {
    assert_eq!(sample_rate_read(&picture_clocked_sound([44_100, 44_100])), (44_100, false));
    assert_eq!(sample_rate_read(&picture_clocked_sound([44_100, 96_000])), (48_000, true));
}

#[test]
fn sound_slots_at_the_picture_rate_take_the_sample_rate_of_most_clips() {
    assert_eq!(sample_rate_read(&picture_clocked_sound([96_000, 44_100, 44_100])), (44_100, false));
    assert_eq!(sample_rate_read(&picture_clocked_sound([44_100, 96_000, 44_100, 96_000])), (48_000, true));
    assert_eq!(sample_rate_read(&picture_clocked_sound([44_100, 96_000, 44_100, 88_200])), (48_000, true), "most, but not more than half");
}

#[test]
fn a_wave_header_without_sound_data_gives_its_sample_rate() {
    let bytes = picture_clocked_sound([44_100, 44_100]);
    let bytes = replaced(&replaced(&bytes, b"\x10\0data", b"\x10\0none"), &rational(44_100, 1), &rational(25, 1));
    assert_eq!(sample_rate_read(&bytes), (44_100, false));
}

#[test]
fn media_that_states_only_a_picture_rate_is_left_out_of_the_sample_rate() {
    let bytes = picture_clocked_sound([44_100, 96_000]);
    let headless = headless(&bytes, 96_000);
    for picture_rate in [rational(25, 1), rational(30_000, 1001)] {
        let bytes = replaced(&headless, &rational(96_000, 1), &picture_rate);
        assert_eq!(sample_rate_read(&bytes), (44_100, false));
    }
}

#[test]
fn a_rate_with_a_denominator_counts_like_the_same_whole_rate() {
    let bytes = picture_clocked_sound([44_100, 96_000]);
    let halved = replaced(&headless(&headless(&bytes, 44_100), 96_000), &rational(44_100, 1), &rational(88_200, 2));
    assert_eq!(sample_rate_read(&halved), (48_000, true));
}

#[test]
fn media_that_states_no_rate_is_left_out_of_the_sample_rate() {
    let bytes = picture_clocked_sound([44_100, 96_000]);
    let unrated = replaced(&headless(&bytes, 96_000), &rational(96_000, 1), &rational(0, 1));
    assert_eq!(sample_rate_read(&unrated), (44_100, false));
}

#[test]
fn an_audio_rate_counts_from_the_descriptor_or_the_slot_of_the_source() {
    let bytes = headless(&picture_clocked_sound([44_100, 96_000]), 96_000);
    let (audio, picture) = (rational(96_000, 1), rational(25, 1));
    let stated: Vec<usize> = bytes.windows(audio.len()).enumerate().filter(|(_, w)| *w == audio).map(|(at, _)| at).collect();
    assert!(stated.len() > 1);
    for at in stated {
        let mut bytes = bytes.clone();
        bytes[at..at + picture.len()].copy_from_slice(&picture);
        assert_eq!(sample_rate_read(&bytes), (48_000, true));
    }
}

#[test]
fn a_header_with_a_picture_rate_is_left_out_of_the_sample_rate() {
    let bytes = picture_clocked_sound([44_100, 96_000]);
    assert_eq!(sample_rate_read(&replaced(&bytes, &wave_format(96_000), &wave_format(25))), (44_100, false));
}

#[test]
fn bento_values_round_trip() {
    let mut w = bento::Writer::new();
    let a = w.new_object();
    let b = w.new_object();
    w.set(a, "Test:Small", "test:Bytes", &[1, 2]);
    w.set(a, "Test:Empty", "test:Bytes", &[]);
    w.set(b, "Test:Big", "test:Bytes", &vec![9; 100_000]);
    w.set_references(a, &[b]);
    let bytes = w.finish();
    let c = Container::open(&bytes).unwrap();
    assert_eq!(c.get(a, "Test:Small"), Some(vec![1, 2]));
    assert_eq!(c.get(a, "Test:Empty"), Some(vec![]));
    assert_eq!(c.get(b, "Test:Big").map(|v| v.len()), Some(100_000));
    assert_eq!(c.resolve(a, b), b);
    assert_eq!(c.name_of(c.id_of("Test:Big").unwrap()), Some("Test:Big"));
    assert!(Container::open(&bytes[..bytes.len() - 1]).is_err());
}
