//! Structural checks of written OMF files: the Bento label and TOC, and the required properties of
//! the OMF Interchange 2.0 classes written.

use std::collections::HashMap;

use super::bento::{self, Container};
use super::testbento::{PROPERTY_NAME, Standard, TYPE_NAME};
use super::write::rational;
use super::*;
use crate::growth_tests::Omf;
use crate::model::{CClip, CItem, Gain, Source};
use crate::testdoc::{IDENTITY, channels_of_files, pcm_ramp, sound_only};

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
        ("WAVE", &["OMFI:MDAT:MobID", "OMFI:WAVE:AudioData"]),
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
    assert_eq!(u16::from_be_bytes([l[12], l[13]]), 2, "Bento major version");
    let c = Container::open(&bytes).unwrap();
    let class = |o: u32| c.get(o, "OMFI:OOBJ:ObjClass").map(|v| String::from_utf8_lossy(&v).to_string());
    let mut by_class: HashMap<String, Vec<u32>> = HashMap::new();
    for &o in c.objects.keys() {
        if let Some(k) = class(o) {
            by_class.entry(k).or_default().push(o);
        }
    }
    assert_required_properties(&c, &by_class);
    assert_eq!(by_class["HEAD"], [1], "the header is the object of the container");
    assert_eq!(by_class["CMOB"].len(), 1);
    let head = by_class["HEAD"][0];
    assert_eq!(c.get(head, "OMFI:HEAD:Version"), Some(vec![2, 0]));
    assert_eq!(c.get(head, "OMFI:HEAD:ByteOrder"), Some(b"MM".to_vec()));
    for &id in &by_class["IDNT"] {
        assert_eq!(c.get(id, "OMFI:IDNT:IDByteOrder").map(|v| v.len()), Some(2));
    }
    // object references resolve to objects of the right class
    let refs = |o: u32, p: &str| -> Vec<u32> {
        let v = c.get(o, p).unwrap();
        let n = u16::from_be_bytes([v[0], v[1]]) as usize;
        v[2..].as_chunks::<4>().0.iter().take(n).map(|&k| c.resolver(o, p)(k).unwrap()).collect()
    };
    let one = |o: u32, p: &str| -> u32 { c.resolver(o, p)(c.field(o, p).unwrap()).unwrap() };
    for m in refs(head, "OMFI:HEAD:Mobs") {
        assert!(matches!(class(m).as_deref(), Some("CMOB" | "MMOB" | "SMOB")));
        for s in refs(m, "OMFI:MOBJ:Slots") {
            assert_eq!(class(s).as_deref(), Some("MSLT"));
            assert_eq!(class(one(s, "OMFI:MSLT:TrackDesc")).as_deref(), Some("TRKD"));
        }
    }
    // embedded media: WAVE data is a WAVE file of the file mob it names
    for w in &by_class["WAVE"] {
        let data = c.get(*w, "OMFI:WAVE:AudioData").unwrap();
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
    (doc.compositions[0].sample_rate, report.mentions("assumed"))
}

#[test]
fn sound_slots_at_the_picture_rate_take_the_sample_rate_their_media_share() {
    assert_eq!(sample_rate_read(&picture_clocked_sound([44_100, 44_100])), (44_100, false));
    assert_eq!(sample_rate_read(&picture_clocked_sound([44_100, 96_000])), (48_000, true));
}

#[test]
fn sound_slots_at_the_picture_rate_take_the_sample_rate_of_most_clips() {
    assert_eq!(sample_rate_read(&picture_clocked_sound([96_000, 44_100, 44_100])), (44_100, true));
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
fn varying_gain_writes_control_points_with_data_kind_and_edit_hint() {
    let mut doc = sound_only(None);
    let CItem::Clip(clip) = &mut doc.compositions[0].tracks[0].items[0] else { panic!("expected a clip") };
    clip.gain = Some(Gain::Varying { linear: true, points: vec![(craft_timeline::Tick::ZERO, 0.5), (clip.len, 1.0)] });
    let bytes = write(&doc, &IDENTITY, &mut Report::default()).unwrap();
    let c = Container::open(&bytes).unwrap();
    let points: Vec<_> = c.object_ids().filter(|&id| c.field(id, "OMFI:OOBJ:ObjClass") == Some(*b"CTLP")).collect();
    assert_eq!(points.len(), 2);
    for id in points {
        let key = c.field(id, "OMFI:CTLP:DataKind").unwrap();
        let kind = c.resolver(id, "OMFI:CTLP:DataKind")(key).unwrap();
        assert_eq!(c.field(kind, "OMFI:OOBJ:ObjClass"), Some(*b"DDEF"));
        assert_eq!(c.get(id, "OMFI:CTLP:EditHint").map(|v| v.len()), Some(2));
    }
}

#[test]
fn bento_values_round_trip() {
    let mut w = bento::Writer::new();
    let a = w.new_object();
    let b = w.new_object();
    w.set(a, "Test:Small", "test:Bytes", &[1, 2]);
    w.set(a, "Test:Empty", "test:Bytes", &[]);
    w.set(b, "Test:Big", "test:Bytes", &vec![9; 100_000]);
    w.set_with_references(a, "Test:Link", "test:Reference", &b.to_be_bytes(), &[b]);
    let bytes = w.finish();
    let c = Container::open(&bytes).unwrap();
    assert_eq!(c.get(a, "Test:Small"), Some(vec![1, 2]));
    assert_eq!(c.get(a, "Test:Empty"), Some(vec![]));
    assert_eq!(c.get(b, "Test:Big").map(|v| v.len()), Some(100_000));
    assert_eq!([b, a].map(|id| c.resolver(a, "Test:Link")(id.to_be_bytes())), [Some(b), None]);
    assert_eq!(c.name_of(c.id_of("Test:Big").unwrap()), Some("Test:Big"));
    assert!(Container::open(&bytes[..bytes.len() - 1]).is_err());
}

/// Object, property, type, the id of the reference list and the bytes of a value.
type TocValue = (u32, u32, u32, Option<u32>, Vec<u8>);

/// The values of a written file, read from its TOC without [`Container`]. Every operation has the operands
/// of the Bento specification, chapter 7.
fn toc_values(file: &[u8]) -> Vec<TocValue> {
    let number = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
    let label = file.len() - 24;
    assert_eq!(file[label + 8..label + 16], [0, 0, 0, 1, 0, 2, 0, 0], "flags, buffer length and version");
    let (start, len) = (number(label + 16) as usize, number(label + 20) as usize);
    assert_eq!(start + len, label);
    let mut values: Vec<TocValue> = Vec::new();
    for buffer in (start..label).step_by(1024) {
        let end = label.min(buffer + 1024);
        assert_eq!((file[buffer], file[buffer + 13]), (1, 4), "a buffer starts with the full ids and the generation");
        let mut at = buffer;
        while at < end {
            let (code, first) = (file[at], at + 1);
            let last = values.last().map(|v| (v.0, v.1));
            at = first;
            match code {
                1 => values.push((number(first), number(first + 4), number(first + 8), None, Vec::new())),
                2 => values.push((last.unwrap().0, number(first), number(first + 4), None, Vec::new())),
                3 => values.push((last.unwrap().0, last.unwrap().1, number(first), None, Vec::new())),
                4 => assert_eq!(number(first), 1),
                5 => {
                    let from = number(first) as usize;
                    values.last_mut().unwrap().4 = file[from..from + number(first + 4) as usize].to_vec();
                }
                9 => {}
                10..=13 => values.last_mut().unwrap().4 = file[first..first + usize::from(code) - 9].to_vec(),
                15 => values.last_mut().unwrap().3 = Some(number(first)),
                24 => {
                    assert!(file[at..end].iter().all(|&b| b == 0xFF));
                    at = end;
                }
                other => panic!("operation {other}"),
            }
            at += match code {
                1 => 12,
                2 | 5 => 8,
                9 | 24 => 0,
                _ => 4,
            };
            assert!(at <= end, "operation {code} goes past its buffer");
        }
    }
    values
}

#[test]
fn a_written_container_has_the_layout_of_the_specification() {
    let bytes = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut Report::default()).unwrap();
    let values = toc_values(&bytes);
    assert!(values.is_sorted_by_key(|v| (v.0, v.1)));
    let label = bytes.len() - 24;
    let toc = u32::from_be_bytes(bytes[label + 16..label + 20].try_into().unwrap()) as usize;
    let next = values.iter().map(|v| v.0).max().unwrap() + 1;
    let container: Vec<_> = values.iter().filter(|v| v.0 == 1 && v.1 < 0x10000).map(|v| (v.1, v.2, v.4.as_slice())).collect();
    let expected =
        [(2, 19, &next.to_be_bytes()[..]), (3, 19, &[0, 1, 0, 0]), (4, 19, &bytes[toc..label]), (5, 19, &bytes[..]), (6, 19, &[0, 0, 0, 0])];
    assert_eq!(container, expected);
    // only the container has an id that the specification keeps for itself
    assert!(values.iter().all(|v| v.0 == 1 || v.0 >= 0x10000));

    let name = |id: u32| values.iter().find(|v| v.0 == id && matches!(v.1, 23 | 24)).map(|v| v.4.as_slice());
    let mut lists = 0;
    for (obj, property, ty, list, value) in &values {
        let targets = match name(*ty) {
            Some(b"omfi:ObjRef\0") => &value[..],
            Some(b"omfi:ObjRefArray\0") => &value[2..],
            _ => &[],
        };
        // a value with references names an object with their keys and ids, and no other value does
        let mut keys: Vec<&[u8]> = targets.chunks(4).collect();
        keys.sort_unstable();
        keys.dedup();
        let pairs: Vec<u8> = keys.iter().flat_map(|key| key.repeat(2)).collect();
        let of_list = list.map(|id| values.iter().filter(|v| v.0 == id).map(|v| (v.1, v.2, v.4.as_slice())).collect::<Vec<_>>());
        assert_eq!(of_list, (!keys.is_empty()).then(|| vec![(31, 32, pairs.as_slice())]), "property {property} of {obj}");
        lists += usize::from(list.is_some());
    }
    assert_eq!(lists, values.iter().filter(|v| v.1 == 31).count(), "each list belongs to one value");
}

/// Files that earlier versions wrote have the version 1 layout.
#[test]
fn a_file_in_the_version_1_layout_reads_like_a_new_one() {
    let mut report = Report::default();
    let doc = sound_only(Some(vec![7; 480 * 4]));
    let old = write::container(&doc, &IDENTITY, &mut report).unwrap().finish_version_1();
    assert_eq!(old[old.len() - 12..old.len() - 10], [0, 1], "Bento major version");
    let new = read(&write(&doc, &IDENTITY, &mut report).unwrap(), &mut report).unwrap();
    assert_eq!(read(&old, &mut report).unwrap(), new);
    assert!(new.sources[0].embedded.is_some());
    assert!(!report.has_warnings(), "{report}");
}

#[test]
fn a_file_or_a_list_past_the_limits_of_the_format_is_an_error() {
    let mut doc = sound_only(Some(vec![7; 480 * 4]));
    let len = write(&doc, &IDENTITY, &mut Report::default()).unwrap().len();
    // the last limit is less than the audio alone
    for (max, fits) in [(len, true), (len - 1, false), (480 * 4 - 1, false)] {
        let written = write::write_within(&doc, &IDENTITY, &mut Report::default(), max);
        assert_eq!(written.is_ok(), fits, "{max} bytes");
        assert!(fits || matches!(written, Err(crate::Error::Other(message)) if message.contains("4 GiB")));
    }

    let rate = doc.compositions[0].rate;
    for (items, fits) in [(65_535, true), (65_536, false)] {
        doc.compositions[0].tracks[0].items = vec![CItem::Filler(rate.tick_of(1)); items];
        let written = write(&doc, &IDENTITY, &mut Report::default());
        assert_eq!(written.is_ok(), fits, "{items} items");
        assert!(fits || matches!(written, Err(crate::Error::Other(message)) if message.contains("65,535")));
    }
}

/// The big-endian file `bytes` of this crate's writer with keys that are not the ids of the objects.
pub(super) fn in_the_standard_layout(bytes: &[u8]) -> Vec<u8> {
    standard_layout(bytes, |b, _, value| b.segment(5, value))
}

/// The same, with `segment` storing each value, given the name of its property.
pub(super) fn standard_layout(bytes: &[u8], mut segment: impl FnMut(&mut Standard, Option<&str>, &[u8])) -> Vec<u8> {
    let c = Container::open(bytes).unwrap();
    let mut b = Standard::new(false);
    let mut lists: Vec<(u32, u32)> = Vec::new();
    for (&obj, props) in &c.objects {
        // without what describes the container and its reference lists
        for p in props.iter().filter(|p| p.prop >= bento::MIN_USER_ID || matches!(p.prop, TYPE_NAME | PROPERTY_NAME)) {
            let mut value = c.value(p).unwrap();
            let first_key = match c.name_of(p.ty) {
                Some("omfi:ObjRef") => Some(0),
                Some("omfi:ObjRefArray") => Some(2),
                _ => None,
            };
            b.op(1, &[obj, p.prop, p.ty]);
            if let Some(at) = first_key {
                let list = 0x20000 + lists.last().map_or(0, |l| l.0 + 1 - 0x20000);
                b.op(15, &[list]);
                for key in value[at..].as_chunks_mut::<4>().0 {
                    let id = u32::from_be_bytes(*key);
                    *key = (id + 0x5000_0000).to_be_bytes();
                    lists.push((list, id));
                }
            }
            segment(&mut b, c.name_of(p.prop), &value);
        }
    }
    for of_value in lists.chunk_by(|a, b| a.0 == b.0) {
        let pairs: Vec<(u32, u32)> = of_value.iter().map(|&(_, id)| (id + 0x5000_0000, id)).collect();
        b.list(of_value[0].0, &pairs);
    }
    b.finish()
}

#[test]
fn a_file_in_the_standard_layout_reads_like_one_of_ours() {
    let mut report = Report::default();
    let ours = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut report).unwrap();
    let doc = read(&ours, &mut report).unwrap();
    assert_eq!(doc.compositions[0].tracks[0].items.len(), 3);
    assert_eq!(read(&in_the_standard_layout(&ours), &mut report).unwrap(), doc);
    assert!(!report.has_warnings(), "{report}");
}

fn little_endian_file(marker: Option<&[u8]>) -> Vec<u8> {
    let [class, order, mobs, primary, name, ty] = [0x10000, 0x10001, 0x10002, 0x10003, 0x10004, 0x10005];
    let [slots, segment, start] = [0x10006, 0x10007, 0x10008];
    let [head, first, second, slot, timecode] = [0x10010, 0x10011, 0x10012, 0x10013, 0x10014];
    let mut b = Standard::new(true);
    for (id, text) in [
        (class, "OMFI:OOBJ:ObjClass"),
        (order, "OMFI:HEAD:ByteOrder"),
        (mobs, "OMFI:HEAD:Mobs"),
        (primary, "OMFI:HEAD:PrimaryMobs"),
        (name, "OMFI:MOBJ:Name"),
        (slots, "OMFI:MOBJ:Slots"),
        (segment, "OMFI:MSLT:Segment"),
        (start, "OMFI:TCCP:Start"),
    ] {
        b.name(id, PROPERTY_NAME, text);
    }
    b.op(1, &[head, class, ty]);
    b.segment(5, b"HEAD");
    if let Some(marker) = marker {
        b.op(2, &[order, ty]);
        b.segment(5, marker);
    }
    for (property, list, keys) in [(mobs, 0x20000, &[1, 2][..]), (primary, 0x20001, &[1])] {
        b.op(2, &[property, ty]);
        b.op(15, &[list]);
        let mut value = b.u16(keys.len() as u16).to_vec();
        value.extend(keys.iter().flat_map(|&key| b.u32(key)));
        b.segment(5, &value);
    }
    // the end of a longer name is left after the NUL
    for (id, text) in [(first, "First"), (second, "Second\0name")] {
        b.op(1, &[id, class, ty]);
        b.segment(5, b"CMOB");
        b.op(2, &[name, ty]);
        b.segment(5, text.as_bytes());
    }
    b.op(2, &[slots, ty]);
    b.segment(5, &[b.u16(1).as_slice(), &b.u32(slot)].concat());
    b.op(1, &[slot, class, ty]);
    b.segment(5, b"MSLT");
    b.op(2, &[segment, ty]);
    b.segment(5, &b.u32(timecode));
    b.op(1, &[timecode, class, ty]);
    b.segment(5, b"TCCP");
    b.op(2, &[start, ty]);
    b.segment(5, &b.u32(25));
    b.list(0x20000, &[(1, first), (2, second)]);
    // the same key stands for another object in the other value
    b.list(0x20001, &[(1, second)]);
    b.finish()
}

#[test]
fn a_little_endian_file_reads_its_reference_arrays() {
    for marker in [Some(&b"II"[..]), None, Some(&b"M?"[..])] {
        let mut report = Report::default();
        let doc = read(&little_endian_file(marker), &mut report).unwrap();
        assert_eq!(doc.compositions.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Second"]);
        assert_eq!(doc.compositions[0].start_tc, 25);
        assert!(!report.has_warnings(), "{report}");
    }
}

#[test]
fn a_reference_missing_from_its_list_is_reported_and_not_taken_as_an_id() {
    let mut report = Report::default();
    let ours = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut report).unwrap();
    let whole = read(&ours, &mut report).unwrap().compositions.remove(0).tracks.remove(0).items;
    assert!(matches!(whole[..], [CItem::Clip(_), CItem::Transition(_), CItem::Clip(_)]));
    let mut file = in_the_standard_layout(&ours);
    let c = Container::open(&file).unwrap();
    let components = |o: u32| c.get(o, "OMFI:SEQU:Components").filter(|v| v.len() == 2 + 3 * 4);
    let (sequence, value) = c.object_ids().find_map(|o| Some((o, components(o)?))).unwrap();
    // in place of the key of the transition, the value holds its id, which its list does not have as a key
    let id = c.resolver(sequence, "OMFI:SEQU:Components")(value[6..10].try_into().unwrap()).unwrap();
    let at = file.windows(value.len()).position(|w| w == value).unwrap();
    file[at + 6..at + 10].copy_from_slice(&id.to_be_bytes());
    assert!(!report.has_warnings(), "{report}");
    let items = read(&file, &mut report).unwrap().compositions.remove(0).tracks.remove(0).items;
    // the second clip does not move up to the first: the rest of the sequence is a gap
    assert!(matches!(&items[..], [first, CItem::Filler(_)] if *first == whole[0]), "{items:?}");
    assert!(report.mentions("does not list"), "{report}");
}

#[test]
fn embedded_audio_that_cannot_be_read_is_reported() {
    let mut report = Report::default();
    let bytes = write(&sound_only(Some(vec![7; (16 << 20) + 4])), &IDENTITY, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(read(&bytes, &mut report).unwrap().sources[0].embedded, None);
    assert!(report.mentions("over 16 MiB"), "{report}");
}

#[test]
fn embedded_audio_outside_the_file_is_skipped_and_reported() {
    let mut report = Report::default();
    let ours = write(&sound_only(Some(vec![7; 4])), &IDENTITY, &mut report).unwrap();
    let file = standard_layout(&ours, |b, property, value| {
        if property == Some("OMFI:WAVE:AudioData") {
            b.op(5, &[u32::MAX, value.len() as u32]);
        } else {
            b.segment(5, value);
        }
    });
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(read(&file, &mut report).unwrap().sources[0].embedded, None);
    assert!(report.mentions("lies outside the file"), "{report}");
}

/// A file mob with three tracks, whose descriptor and embedded audio give different numbers of channels.
/// A source's channel is one that the audio has.
#[test]
fn a_tracks_channel_is_one_of_the_embedded_audio() {
    let wave = |pcm: &[u8], channels| craft_audio::pcm_wav_file(pcm, channels, 48_000, 16);
    for (described, stored, expected) in
        [(3, 1, [(None, 1, 1); 3]), (1, 2, [(None, 2, 2); 3]), (3, 2, [(Some(0), 1, 2), (Some(1), 1, 2), (Some(1), 1, 2)])]
    {
        let mut omf = Omf::new();
        let id = [1; 12];
        let media = omf.obj(b"WAVE");
        omf.w.set(media, "OMFI:MDAT:MobID", "omfi:UID", &id);
        omf.w.set(media, "OMFI:WAVE:Data", "omfi:DataValue", &wave(&pcm_ramp(100, stored, 3), stored as u16));
        let desc = omf.obj(b"WAVD");
        omf.w.set(desc, "OMFI:WAVD:Summary", "omfi:DataValue", &wave(&[], described));
        let segments = [1, 2, 3].map(|_| omf.component(b"SCLP"));
        let file = omf.mob(b"SMOB", &id, &segments);
        omf.w.set(file, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &desc.to_be_bytes());
        let clips = [1u32, 2, 3].map(|track| {
            let clip = omf.component(b"SCLP");
            omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &id);
            omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &track.to_be_bytes());
            clip
        });
        let composition = omf.mob(b"CMOB", &[0xFF; 12], &clips);
        let mut report = Report::default();
        let doc = read(&omf.finish(&[file, composition]), &mut report).unwrap();
        assert!(!report.has_warnings(), "{report}");
        let channels: Vec<_> = doc.sources.iter().map(|s| (s.channel, s.channels, s.file_channels)).collect();
        assert_eq!(channels, expected, "{described} described, {stored} stored");
    }
}

/// What a slot of a stereo file has: a source clip or a timecode, with or without its data kind.
#[derive(Clone, Copy, Debug)]
enum In {
    Sound,
    ClipWithoutKind,
    Timecode,
    TimecodeWithoutKind,
}

/// The channel and channel count of the sources that clips on the source clips' tracks of a stereo file
/// give. Each of `tracks` is the track id, the physical track and what its slot has.
fn channels_of_stereo_file(tracks: &[(u32, Option<u32>, In)]) -> Vec<(Option<u32>, u32)> {
    let mut omf = Omf::new();
    let id = [1; 12];
    let desc = omf.obj(b"WAVD");
    omf.w.set(desc, "OMFI:WAVD:Summary", "omfi:DataValue", &craft_audio::pcm_wav_file(&[], 2, 48_000, 16));
    omf.w.set(desc, "OMFI:MDFL:SampleRate", "omfi:Rational", &[48_000i32.to_be_bytes(), 1i32.to_be_bytes()].concat());
    let timecode_kind = omf.obj(b"DDEF");
    omf.w.set(timecode_kind, "OMFI:DDEF:DataKindID", "omfi:UniqueName", b"omfi:data:Timecode\0");
    let slots: Vec<_> = tracks
        .iter()
        .map(|&(track, physical, content)| {
            let segment = match content {
                In::Sound => omf.component(b"SCLP"),
                In::ClipWithoutKind => omf.obj(b"SCLP"),
                In::Timecode | In::TimecodeWithoutKind => omf.obj(b"TCCP"),
            };
            if matches!(content, In::Timecode) {
                omf.w.set(segment, "OMFI:CPNT:DataKind", "omfi:ObjRef", &timecode_kind.to_be_bytes());
            }
            (track, physical, segment)
        })
        .collect();
    let file = omf.mob_with_tracks(b"SMOB", &id, &slots);
    omf.w.set(file, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &desc.to_be_bytes());
    let clips: Vec<u32> = tracks
        .iter()
        .filter(|(_, _, content)| matches!(content, In::Sound | In::ClipWithoutKind))
        .map(|(track, ..)| {
            let clip = omf.component(b"SCLP");
            omf.w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &id);
            omf.w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &track.to_be_bytes());
            clip
        })
        .collect();
    let composition = omf.mob(b"CMOB", &[0xFF; 12], &clips);
    let mut report = Report::default();
    let doc = read(&omf.finish(&[file, composition]), &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    doc.sources.iter().map(|s| (s.channel, s.channels)).collect()
}

#[test]
fn a_timecode_slot_does_not_make_a_stereo_file_mono() {
    for timecode in [In::Timecode, In::TimecodeWithoutKind] {
        for tracks in [[(1, Some(1), In::Sound), (2, None, timecode)], [(1, None, timecode), (2, Some(1), In::Sound)]] {
            assert_eq!(channels_of_stereo_file(&tracks), [(None, 2)], "{tracks:?}");
        }
    }
}

/// The specification requires the data kind, but a file without it still has its channels.
#[test]
fn a_source_clip_without_a_data_kind_counts_as_sound() {
    let tracks = [(1, None, In::Sound), (2, None, In::ClipWithoutKind)];
    assert_eq!(channels_of_stereo_file(&tracks), [(Some(0), 1), (Some(1), 1)]);
}

#[test]
fn a_sources_channel_is_its_physical_track() {
    for (physical, expected) in [
        ([Some(1), Some(2)], [0, 1]),
        ([Some(2), Some(1)], [1, 0]),
        // the file has two channels
        ([Some(0), Some(9)], [0, 1]),
        // without a physical track the track id counts
        ([None, Some(1)], [1, 0]),
    ] {
        let tracks = [(10, physical[0], In::Sound), (20, physical[1], In::Sound), (30, None, In::Timecode)];
        assert_eq!(channels_of_stereo_file(&tracks), expected.map(|channel| (Some(channel), 1)), "{physical:?}");
    }
}

/// The only track of a stereo file has its second channel when its physical track says so, and else the whole file.
#[test]
fn the_only_track_of_a_stereo_file_can_be_its_second_channel() {
    for (track, physical, expected) in
        [(1, Some(2), (Some(1), 1)), (2, Some(1), (None, 2)), (2, None, (None, 2)), (2, Some(0), (None, 2)), (2, Some(3), (None, 2))]
    {
        assert_eq!(channels_of_stereo_file(&[(track, physical, In::Sound)]), [expected], "track {track}, physical {physical:?}");
    }
}

/// Each source comes from another media item than the one before it.
#[test]
fn media_items_are_written_in_the_order_of_their_first_sources() {
    let bytes = write(&channels_of_files(4, 1), &IDENTITY, &mut Report::default()).unwrap();
    let c = Container::open(&bytes).unwrap();
    let mut mobs: Vec<u32> = c.objects.keys().copied().filter(|&o| c.has(o, "OMFI:MOBJ:Name")).collect();
    mobs.sort_unstable();
    let names: Vec<_> = mobs.iter().map(|&o| bento::text(&c.get(o, "OMFI:MOBJ:Name").unwrap())).collect();
    // the file mob of each channel, the master mob and the tape
    let mut expected: Vec<_> = (0..4).flat_map(|m| [".wav", ".wav", ".wav", ""].map(|end| format!("{m}-0{end}"))).collect();
    expected.push("S".into());
    assert_eq!(names, expected);
}

#[test]
fn aifc_audio_data_imports_pcm() {
    let aifc = b"FORM\x00\x00\x00\x42AIFC\
                 FVER\x00\x00\x00\x04\xA2\x80\x51\x40\
                 COMM\x00\x00\x00\x17\x00\x01\x00\x00\x00\x01\x00\x10\
                 \x40\x0E\xBB\x80\x00\x00\x00\x00\x00\x00NONE\x00\x00\
                 SSND\x00\x00\x00\x0A\x00\x00\x00\x00\x00\x00\x00\x00\x12\x34";
    let mut report = Report::default();
    let ours = write(&sound_only(Some(vec![7; 4])), &IDENTITY, &mut report).unwrap();
    let file = standard_layout(&ours, |b, property, value| {
        let value: &[u8] = match value {
            b"WAVE" => b"AIFC",
            b"OMFI:WAVE:AudioData\0" => b"OMFI:AIFC:AudioData\0",
            _ if property == Some("OMFI:WAVE:AudioData") => aifc,
            _ => value,
        };
        b.segment(5, value);
    });
    let doc = read(&file, &mut report).unwrap();
    let source = &doc.sources[0];
    assert_eq!(source.embedded.as_deref(), Some(&[0x34, 0x12][..]));
    assert_eq!((source.file_channels, source.sample_rate, source.bits), (1, 48_000, 16));
    assert!(!report.has_warnings(), "{report}");
}
